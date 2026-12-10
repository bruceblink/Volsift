//! Plan-wide read-only preflight. Nothing in this module authorizes mutation.
//!
//! Observations are metadata, not a content snapshot or an atomic source
//! identity check. The direct executor must repeat the prepared item checks
//! under independent final confirmation and a durable journal intent.

use super::{
    AbsoluteChain, CandidateStamp, FilesystemError, Identity, PinnedDir, RelativeChain, components,
    relative_names, verify_disjoint,
};
use crate::{CancellationToken, access::MAX_REQUEST_ENTRIES};
use diskloom_core::{
    CleanupDisposition, Finding, SafetyClass,
    cleanup::{CleanupDestination, CleanupPlan},
};
use diskloom_rules::classify_directory;
use rustix::fs::{self, AtFlags, Dir, FileType, Stat};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MAX_PINNED_DIRS: usize = 512;
const MAX_ENTRIES: usize = 200_000;
const MAX_PATH_BYTES: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 64;

// The existing rules accept these sibling names. Unknown/new requirements
// fail closed until the preflight learns how to validate their markers.
const PROJECT_MARKERS: [&str; 4] = [
    "Cargo.toml",
    "package.json",
    "settings.gradle",
    "settings.gradle.kts",
];

/// Bounded resources for one complete observation pass. Callers may lower,
/// but never raise, the implementation's hard maxima.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanLimits {
    /// Retained root, parent and candidate directory handles.
    pub pinned_dirs: usize,
    /// Total descendant entries across all selected candidates.
    pub entries: usize,
    /// Native path bytes retained in observations and the selected plan.
    pub path_bytes: usize,
    /// Maximum descendant depth relative to a candidate directory.
    pub depth: usize,
}

impl Default for PlanLimits {
    fn default() -> Self {
        Self {
            pinned_dirs: MAX_PINNED_DIRS,
            entries: MAX_ENTRIES,
            path_bytes: MAX_PATH_BYTES,
            depth: MAX_DEPTH,
        }
    }
}

impl PlanLimits {
    fn validate(self) -> Result<(), PlanPreflightError> {
        if self.pinned_dirs == 0
            || self.pinned_dirs > MAX_PINNED_DIRS
            || self.entries == 0
            || self.entries > MAX_ENTRIES
            || self.path_bytes == 0
            || self.path_bytes > MAX_PATH_BYTES
            || self.depth == 0
            || self.depth > MAX_DEPTH
        {
            return Err(PlanPreflightError::InvalidLimits);
        }
        Ok(())
    }
}

/// Failure of the isolated plan observation, never an execution result.
#[derive(Debug, thiserror::Error)]
pub enum PlanPreflightError {
    /// A report cannot be used for quarantine preparation.
    #[error("cleanup plan is invalid or not a quarantine plan")]
    InvalidPlan,
    /// A supplied limit exceeds the allowed bounds.
    #[error("invalid plan preflight resource limits")]
    InvalidLimits,
    /// A resource limit was reached; no partial pass is accepted.
    #[error("plan preflight resource budget exceeded")]
    Budget,
    /// Cancellation was observed during preparation or revalidation.
    #[error("plan preflight cancelled")]
    Cancelled,
    /// An observed directory or file identity overlaps selected candidates.
    #[error("duplicate or overlapping filesystem identity")]
    OverlappingIdentity,
    /// A candidate contains a symlink or special filesystem object.
    #[error("candidate contains an unsupported filesystem object")]
    UnsupportedObject,
    /// Rule metadata or an actual regular project marker no longer matches.
    #[error("cleanup rule or project marker changed")]
    RuleChanged,
    /// Observed logical bytes or entry count differ from the frozen finding.
    #[error("candidate statistics changed; rescan and review required")]
    StatisticsChanged,
    /// An observed path, identity, marker or metadata changed after preparation.
    #[error("prepared plan metadata changed; rescan and review required")]
    ObservationChanged,
    /// A filesystem boundary or I/O check failed.
    #[error(transparent)]
    Filesystem(#[from] FilesystemError),
}

fn cancelled(token: &CancellationToken) -> Result<(), PlanPreflightError> {
    if token.is_cancelled() {
        Err(PlanPreflightError::Cancelled)
    } else {
        Ok(())
    }
}

struct Budget {
    limits: PlanLimits,
    pinned: usize,
    entries: usize,
    bytes: usize,
}

impl Budget {
    fn new(limits: PlanLimits) -> Self {
        Self {
            limits,
            pinned: 0,
            entries: 0,
            bytes: 0,
        }
    }

    fn charge(value: &mut usize, amount: usize, max: usize) -> Result<(), PlanPreflightError> {
        *value = value
            .checked_add(amount)
            .filter(|&next| next <= max)
            .ok_or(PlanPreflightError::Budget)?;
        Ok(())
    }

    fn pin(&mut self, count: usize) -> Result<(), PlanPreflightError> {
        Self::charge(&mut self.pinned, count, self.limits.pinned_dirs)
    }

    fn path(&mut self, path: &Path) -> Result<(), PlanPreflightError> {
        Self::charge(
            &mut self.bytes,
            path.as_os_str().as_bytes().len(),
            self.limits.path_bytes,
        )
    }

    fn entry(&mut self, path: &Path, depth: usize) -> Result<(), PlanPreflightError> {
        if depth > self.limits.depth {
            return Err(PlanPreflightError::Budget);
        }
        Self::charge(&mut self.entries, 1, self.limits.entries)?;
        self.path(path)
    }
}

type ObjectKey = (u64, u64);

fn object_key(identity: &Identity) -> ObjectKey {
    (identity.device, identity.inode)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryObservation {
    key: ObjectKey,
    kind: FileType,
    size: u64,
    mode: u32,
    links: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl EntryObservation {
    #[allow(
        clippy::unnecessary_cast,
        reason = "stat field widths differ on macOS and Linux"
    )]
    fn from_stat(stat: &Stat) -> Result<Self, PlanPreflightError> {
        if stat.st_ino == 0 || stat.st_nlink == 0 {
            return Err(PlanPreflightError::ObservationChanged);
        }
        Ok(Self {
            key: (stat.st_dev as u64, stat.st_ino as u64),
            kind: FileType::from_raw_mode(stat.st_mode),
            size: u64::try_from(stat.st_size)
                .map_err(|_| PlanPreflightError::ObservationChanged)?,
            mode: stat.st_mode as u32,
            links: stat.st_nlink as u64,
            modified: (stat.st_mtime as i64, stat.st_mtime_nsec as i64),
            changed: (stat.st_ctime as i64, stat.st_ctime_nsec as i64),
        })
    }
}

fn observe_entry(
    parent: &PinnedDir,
    name: &OsStr,
    root: &Identity,
) -> Result<Option<EntryObservation>, PlanPreflightError> {
    let stat = match fs::statat(&parent.file, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(error) => return Err(FilesystemError::Inspect(error).into()),
    };
    let observed = EntryObservation::from_stat(&stat)?;
    if observed.key.0 != root.device {
        return Err(FilesystemError::MountBoundary.into());
    }
    #[cfg(target_os = "linux")]
    {
        // A statx mount ID also detects a same-device bind-mounted regular
        // file; a device comparison alone cannot do that.
        use rustix::fs::StatxFlags;
        let required = StatxFlags::MNT_ID | StatxFlags::INO | StatxFlags::TYPE;
        let x = fs::statx(&parent.file, name, AtFlags::SYMLINK_NOFOLLOW, required)
            .map_err(|_| FilesystemError::MountIdentityUnavailable)?;
        if x.stx_mask & required.bits() != required.bits() || x.stx_mnt_id == 0 {
            return Err(FilesystemError::MountIdentityUnavailable.into());
        }
        if x.stx_mnt_id != root.mount {
            return Err(FilesystemError::MountBoundary.into());
        }
        if x.stx_ino != observed.key.1
            || fs::makedev(x.stx_dev_major, x.stx_dev_minor) != observed.key.0
            || FileType::from_raw_mode(u32::from(x.stx_mode)) != observed.kind
        {
            return Err(PlanPreflightError::ObservationChanged);
        }
    }
    Ok(Some(observed))
}

fn rule_evidence(
    parent: &PinnedDir,
    finding: &Finding,
    root: &Identity,
    cancellation: &CancellationToken,
) -> Result<Vec<(&'static str, EntryObservation)>, PlanPreflightError> {
    let mut evidence = Vec::new();
    let mut names = Vec::new();
    for marker in PROJECT_MARKERS {
        cancelled(cancellation)?;
        if let Some(observed) = observe_entry(parent, OsStr::new(marker), root)?
            && observed.kind == FileType::RegularFile
        {
            names.push(marker.to_owned());
            evidence.push((marker, observed));
        }
    }
    let rule = classify_directory(&finding.path, &names).ok_or(PlanPreflightError::RuleChanged)?;
    if finding.rule_id != rule.rule_id
        || finding.category != rule.category
        || finding.confidence != rule.confidence
        || finding.reason != rule.reason
        || finding.safety_class != SafetyClass::ReviewRequired
        || finding.cleanup_disposition != CleanupDisposition::ReportOnly
    {
        return Err(PlanPreflightError::RuleChanged);
    }
    Ok(evidence)
}

#[derive(Debug, PartialEq, Eq)]
struct Inventory {
    entries: BTreeMap<PathBuf, EntryObservation>,
    logical_bytes: u64,
}

#[derive(Default)]
struct Identities {
    directories: HashSet<ObjectKey>,
    // Owner is the original selected finding index. Within a candidate,
    // hard links are counted once; between candidates, reject the alias.
    files: HashMap<ObjectKey, usize>,
}

impl Identities {
    fn protect_roots(source: &AbsoluteChain, quarantine: &AbsoluteChain) -> Self {
        Self {
            directories: source
                .dirs
                .iter()
                .chain(&quarantine.dirs)
                .map(|dir| object_key(&dir.identity))
                .collect(),
            files: HashMap::new(),
        }
    }

    fn directory(&mut self, key: ObjectKey) -> Result<(), PlanPreflightError> {
        if !self.directories.insert(key) {
            return Err(PlanPreflightError::OverlappingIdentity);
        }
        Ok(())
    }

    fn file(&mut self, key: ObjectKey, owner: usize) -> Result<bool, PlanPreflightError> {
        match self.files.entry(key) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(owner);
                Ok(true)
            }
            std::collections::hash_map::Entry::Occupied(entry) if *entry.get() == owner => {
                Ok(false)
            }
            _ => Err(PlanPreflightError::OverlappingIdentity),
        }
    }
}

struct Walker<'a> {
    budget: &'a mut Budget,
    identities: &'a mut Identities,
    root: &'a Identity,
    owner: usize,
    cancellation: &'a CancellationToken,
    inventory: Inventory,
}

impl Walker<'_> {
    fn walk(
        &mut self,
        dir: &PinnedDir,
        path: &mut PathBuf,
        depth: usize,
    ) -> Result<(), PlanPreflightError> {
        cancelled(self.cancellation)?;
        if !dir.identity.same_mount(self.root) {
            return Err(FilesystemError::MountBoundary.into());
        }
        self.identities.directory(object_key(&dir.identity))?;
        let before = CandidateStamp::read(&dir.file)?;
        let mut stream = Dir::read_from(&dir.file).map_err(FilesystemError::Inspect)?;
        while let Some(entry) = stream.read() {
            cancelled(self.cancellation)?;
            let entry = entry.map_err(FilesystemError::Inspect)?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            // A directory stream supplies one native basename; never
            // interpret it as an absolute path or a path containing separators.
            if name.is_empty() || name.contains(&b'/') {
                return Err(FilesystemError::InvalidPath.into());
            }
            let name = OsStr::from_bytes(name);
            path.push(name);
            let child_depth = depth + 1;
            self.budget.entry(path, child_depth)?;
            let observed = observe_entry(dir, name, self.root)?
                .ok_or(PlanPreflightError::ObservationChanged)?;
            match observed.kind {
                FileType::Directory => {
                    let child = dir.open_child(name)?;
                    if object_key(&child.identity) != observed.key
                        || EntryObservation::from_stat(
                            &fs::fstat(&child.file).map_err(FilesystemError::Inspect)?,
                        )? != observed
                    {
                        return Err(PlanPreflightError::ObservationChanged);
                    }
                    self.walk(&child, path, child_depth)?;
                }
                FileType::RegularFile => {
                    if self.identities.file(observed.key, self.owner)? {
                        self.inventory.logical_bytes = self
                            .inventory
                            .logical_bytes
                            .checked_add(observed.size)
                            .ok_or(PlanPreflightError::Budget)?;
                    }
                }
                // The first plan-wide increment deliberately rejects all
                // links/special entries rather than inferring safe move semantics.
                _ => return Err(PlanPreflightError::UnsupportedObject),
            }
            if self
                .inventory
                .entries
                .insert(path.clone(), observed)
                .is_some()
            {
                return Err(PlanPreflightError::ObservationChanged);
            }
            path.pop();
        }
        if CandidateStamp::read(&dir.file)? != before {
            return Err(PlanPreflightError::ObservationChanged);
        }
        cancelled(self.cancellation)
    }
}

fn inventory(
    candidate: &PinnedDir,
    finding: &Finding,
    source_index: usize,
    root: &Identity,
    budget: &mut Budget,
    identities: &mut Identities,
    cancellation: &CancellationToken,
) -> Result<Inventory, PlanPreflightError> {
    let mut walker = Walker {
        budget,
        identities,
        root,
        owner: source_index,
        cancellation,
        inventory: Inventory {
            entries: BTreeMap::new(),
            logical_bytes: 0,
        },
    };
    walker.walk(candidate, &mut PathBuf::new(), 0)?;
    if walker.inventory.logical_bytes != finding.bytes
        || walker.inventory.entries.len() as u64 != finding.item_count
    {
        return Err(PlanPreflightError::StatisticsChanged);
    }
    Ok(walker.inventory)
}

struct Candidate {
    parent: RelativeChain,
    leaf: PinnedDir,
    stamp: CandidateStamp,
    markers: Vec<(&'static str, EntryObservation)>,
    inventory: Inventory,
}

/// Aggregate metadata observation, not reclaimable or allocated bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanObservation {
    /// Original report revision.
    pub report_revision: u64,
    /// Number of selected directories.
    pub selected_count: usize,
    /// Checked descendant directory entries.
    pub observed_entries: usize,
    /// Exact sum of measured candidate logical bytes.
    pub logical_bytes: u128,
    /// Number of retained directory handles.
    pub pinned_dirs: usize,
}

/// Bounded, read-only preparation of a frozen quarantine plan.
/// No write grants, native selections or execution methods are exposed.
/// A successful result is not proof that a later rename is safe.
pub struct PreparedCleanupPlan {
    plan: CleanupPlan,
    source: AbsoluteChain,
    quarantine: AbsoluteChain,
    candidates: Vec<Candidate>,
    limits: PlanLimits,
    observation: PlanObservation,
}

impl PreparedCleanupPlan {
    /// Reuse one pair of root chains, check all selected candidates and
    /// their current rule/metadata inventory. No target directories are
    /// created. The existing quarantine root must be independently selected
    /// by the future trusted caller; passing its path does not grant access.
    pub fn inspect(
        plan: CleanupPlan,
        quarantine_root: &Path,
        limits: PlanLimits,
        cancellation: &CancellationToken,
    ) -> Result<Self, PlanPreflightError> {
        Self::inspect_with_protected_root(
            plan,
            quarantine_root,
            CleanupDestination::Quarantine,
            limits,
            cancellation,
        )
    }

    // The protected root is never a native Trash destination. This shares
    // only the read-only observation and same-volume/disjoint-root checks.
    fn inspect_with_protected_root(
        plan: CleanupPlan,
        quarantine_root: &Path,
        destination: CleanupDestination,
        limits: PlanLimits,
        cancellation: &CancellationToken,
    ) -> Result<Self, PlanPreflightError> {
        limits.validate()?;
        cancelled(cancellation)?;
        if plan.destination() != destination
            || !plan.assessment().can_confirm()
            || plan.entries().len() > MAX_REQUEST_ENTRIES
        {
            return Err(PlanPreflightError::InvalidPlan);
        }
        let mut budget = Budget::new(limits);
        budget.path(plan.root())?;
        budget.path(quarantine_root)?;
        budget.pin(components(plan.root(), true)?.len() + 1)?;
        budget.pin(components(quarantine_root, true)?.len() + 1)?;
        // Reserve the aggregate persistent descriptor and path budget
        // before opening any directories. No per-item copies of root chains.
        for entry in plan.entries() {
            cancelled(cancellation)?;
            budget.path(&entry.finding().path)?;
            budget.pin(relative_names(plan.root(), &entry.finding().path, false)?.len())?;
        }
        let source = AbsoluteChain::open(plan.root())?;
        let quarantine = AbsoluteChain::open(quarantine_root)?;
        verify_disjoint(&source, &quarantine)?;
        let mut candidates = Vec::with_capacity(plan.entries().len());
        let mut identities = Identities::protect_roots(&source, &quarantine);
        let mut logical_bytes = 0_u128;
        for entry in plan.entries() {
            cancelled(cancellation)?;
            let finding = entry.finding();
            let mut names = relative_names(plan.root(), &finding.path, false)?;
            let name = names.pop().ok_or(FilesystemError::InvalidPath)?;
            let parent = RelativeChain::open(source.root(), names)?;
            let leaf = parent.last(source.root()).open_child(&name)?;
            if !leaf.identity.same_mount(&source.root().identity) {
                return Err(FilesystemError::MountBoundary.into());
            }
            let stamp = CandidateStamp::read(&leaf.file)?;
            let markers = rule_evidence(
                parent.last(source.root()),
                finding,
                &source.root().identity,
                cancellation,
            )?;
            let inventory = inventory(
                &leaf,
                finding,
                entry.source_index(),
                &source.root().identity,
                &mut budget,
                &mut identities,
                cancellation,
            )?;
            if CandidateStamp::read(&leaf.file)? != stamp {
                return Err(PlanPreflightError::ObservationChanged);
            }
            logical_bytes += u128::from(inventory.logical_bytes);
            candidates.push(Candidate {
                parent,
                leaf,
                stamp,
                markers,
                inventory,
            });
        }
        let observation = PlanObservation {
            report_revision: plan.report_revision(),
            selected_count: candidates.len(),
            observed_entries: budget.entries,
            logical_bytes,
            pinned_dirs: budget.pinned,
        };
        let prepared = Self {
            plan,
            source,
            quarantine,
            candidates,
            limits,
            observation,
        };
        prepared.revalidate(cancellation)?;
        Ok(prepared)
    }

    /// Return the aggregate of the validated metadata observations.
    pub fn observation(&self) -> PlanObservation {
        self.observation
    }

    /// Re-open and compare all root/parent/candidate identities, markers and
    /// bounded metadata inventories. No hash of file contents is taken;
    /// changes after observation can still race any later mutation.
    pub fn revalidate(&self, cancellation: &CancellationToken) -> Result<(), PlanPreflightError> {
        cancelled(cancellation)?;
        self.source.revalidate()?;
        self.quarantine.revalidate()?;
        verify_disjoint(&self.source, &self.quarantine)?;
        let mut budget = Budget::new(self.limits);
        budget.path(self.plan.root())?;
        budget.path(&self.quarantine.path)?;
        for entry in self.plan.entries() {
            budget.path(&entry.finding().path)?;
        }
        let mut identities = Identities::protect_roots(&self.source, &self.quarantine);
        for (entry, candidate) in self.plan.entries().iter().zip(&self.candidates) {
            cancelled(cancellation)?;
            let finding = entry.finding();
            candidate.parent.revalidate(self.source.root())?;
            let parent = candidate.parent.last(self.source.root());
            let name = finding
                .path
                .file_name()
                .ok_or(FilesystemError::InvalidPath)?;
            let observed = parent.open_child(name)?;
            if observed.identity != candidate.leaf.identity
                || CandidateStamp::read(&observed.file)? != candidate.stamp
            {
                return Err(PlanPreflightError::ObservationChanged);
            }
            let markers =
                rule_evidence(parent, finding, &self.source.root().identity, cancellation)?;
            if markers != candidate.markers {
                return Err(PlanPreflightError::ObservationChanged);
            }
            let current = inventory(
                &observed,
                finding,
                entry.source_index(),
                &self.source.root().identity,
                &mut budget,
                &mut identities,
                cancellation,
            )?;
            if current != candidate.inventory
                || CandidateStamp::read(&observed.file)? != candidate.stamp
            {
                return Err(PlanPreflightError::ObservationChanged);
            }
            // Check the path and rule again after walking, not only before.
            // This reduces the observation window; it cannot make it atomic.
            candidate.parent.revalidate(self.source.root())?;
            let final_leaf = parent.open_child(name)?;
            if final_leaf.identity != candidate.leaf.identity
                || CandidateStamp::read(&final_leaf.file)? != candidate.stamp
                || rule_evidence(parent, finding, &self.source.root().identity, cancellation)?
                    != candidate.markers
            {
                return Err(PlanPreflightError::ObservationChanged);
            }
        }
        self.source.revalidate()?;
        self.quarantine.revalidate()?;
        cancelled(cancellation)
    }
}

#[path = "filesystem_journal.rs"]
mod journal;
pub use journal::{
    ConfiguredJournalStore, DirectExecutionError, DurableArchiveIndex, DurableCleanupJournal,
    DurableJournalArchive, DurableReconciliationReceipt, DurableRestoreReport,
    DurableRetentionSeal, JournalError, JournalItemState, JournalReport, JournalStatus,
    JournalStoreEntry, JournalStoreInventory, JournalStoreReceiptKind, LocalDirectorySelection,
    MAX_DIRECT_CLEANUP_ITEMS, MoveOutcome, ReconciliationAccessBackend, ReconciliationRequest,
    RecoveryAccessBackend, RecoveryContext, RecoveryCoordination, RecoveryDisposition,
    RecoveryEntryReview, RecoveryError, RecoveryLocation, RecoveryRequest, RecoveryReview,
    RestoreAccessBackend, RestoreAttempt, RestoreError, RestoreHistory, RestoreInFlight,
    RestoreOutcome, RestorePreview, RestoreRequest, RestoreState, RetentionAccessBackend,
    RetentionRequest, SystemTrashReport, SystemTrashState, UncertainRestoreObservation,
};

#[cfg(any(target_os = "macos", test))]
pub use journal::{SystemTrashBackend, SystemTrashContext, SystemTrashError, SystemTrashRequest};

#[cfg(test)]
#[path = "filesystem_plan_tests.rs"]
mod tests;
