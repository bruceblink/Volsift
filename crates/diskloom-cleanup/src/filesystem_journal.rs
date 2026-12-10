//! B1-c1: append-only, durable move-intent journal for the future cleanup domain.
//!
//! This is deliberately disconnected from the legacy executor. Journal records
//! are observations, never OS write authority, and cannot resume a mutation
//! after restart. B1-c2 must implement independently authorized reconciliation
//! and restore intents. The caller must provide a trusted private local store;
//! checksums and advisory locks do not defend against a malicious same-UID writer.

use super::super::{
    AbsoluteChain, FilesystemError, Identity, components, relative_names, same_chain,
};
use super::{PlanPreflightError, PreparedCleanupPlan, object_key};
use crate::{CancellationToken, access::CleanupRequest, receipt::NativePath};
use diskloom_access::GrantRef;
use rustix::{
    fs::{self, AtFlags, Mode, OFlags},
    process::geteuid,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const VERSION: u32 = 1;
const MAX_JOURNAL_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTINUATION_ATTEMPTS: u8 = 16;
const MAX_RESTORE_HISTORY_BYTES: usize = 16 * 1024 * 1024;
const MAX_OBSERVATION_BYTES: usize = 2048;
const MAX_RETENTION_BYTES: usize = 4096;
const MAX_JOURNAL_ITEMS: usize = 512;
const MAX_EVENT_FRAME_BYTES: usize = 512;
const MAX_NATIVE_PATH: usize = 32_768;

type ObjectKey = (u64, u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RootRecord {
    path: NativePath,
    object: ObjectKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemRecord {
    index: usize,
    source: NativePath,
    destination: NativePath,
    object: ObjectKey,
    rule_id: String,
    bytes: u64,
    item_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    operation_id: Uuid,
    session_id: Uuid,
    request_id: Uuid,
    scan_grant: GrantRef,
    report_revision: u64,
    source: RootRecord,
    quarantine: RootRecord,
    items: Vec<ItemRecord>,
}

impl Manifest {
    fn from_prepared(
        prepared: &PreparedCleanupPlan,
        request: &CleanupRequest,
        operation_id: Uuid,
    ) -> Result<Self, JournalError> {
        if request.plan() != &prepared.plan {
            return Err(JournalError::InvalidManifest);
        }
        let source = &prepared.source;
        let quarantine = &prepared.quarantine;
        let mut items = Vec::with_capacity(prepared.candidates.len());
        for (entry, candidate) in prepared.plan.entries().iter().zip(&prepared.candidates) {
            let finding = entry.finding();
            let index = entry.source_index();
            let destination =
                destination_path(&quarantine.path, operation_id, index, &finding.path)?;
            items.push(ItemRecord {
                index,
                source: NativePath::from_path(&finding.path),
                destination: NativePath::from_path(&destination),
                object: object_key(&candidate.leaf.identity),
                rule_id: finding.rule_id.clone(),
                bytes: finding.bytes,
                item_count: finding.item_count,
            });
        }
        let manifest = Self {
            operation_id,
            session_id: request.key().session_id,
            request_id: request.key().request_id,
            scan_grant: request.scan_grant(),
            report_revision: prepared.plan.report_revision(),
            source: RootRecord {
                path: NativePath::from_path(&source.path),
                object: object_key(&source.root().identity),
            },
            quarantine: RootRecord {
                path: NativePath::from_path(&quarantine.path),
                object: object_key(&quarantine.root().identity),
            },
            items,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), JournalError> {
        if self.operation_id.is_nil()
            || self.session_id.is_nil()
            || self.request_id.is_nil()
            || self.scan_grant.generation == 0
            || self.items.is_empty()
            || self.items.len() > MAX_JOURNAL_ITEMS
        {
            return Err(JournalError::InvalidManifest);
        }
        let source = checked_path(&self.source.path)?;
        let quarantine = checked_path(&self.quarantine.path)?;
        if source.starts_with(&quarantine)
            || quarantine.starts_with(&source)
            || self.source.object == self.quarantine.object
            || self.source.object.0 != self.quarantine.object.0
            || self.source.object.1 == 0
            || self.quarantine.object.1 == 0
        {
            return Err(JournalError::InvalidManifest);
        }
        let mut objects = HashSet::new();
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut previous = None;
        for item in &self.items {
            let path = checked_path(&item.source)?;
            let destination = checked_path(&item.destination)?;
            if previous.is_some_and(|old| old >= item.index)
                || item.object.0 != self.source.object.0
                || item.object.1 == 0
                || item.object == self.source.object
                || item.object == self.quarantine.object
                || !objects.insert(item.object)
                || item.rule_id.is_empty()
                || item.rule_id.len() > 256
                || relative_names(&source, &path, false).is_err()
                || paths
                    .iter()
                    .any(|other| path.starts_with(other) || other.starts_with(&path))
                || destination
                    != destination_path(&quarantine, self.operation_id, item.index, &path)?
            {
                return Err(JournalError::InvalidManifest);
            }
            previous = Some(item.index);
            paths.push(path);
        }
        Ok(())
    }
}

fn checked_path(value: &NativePath) -> Result<PathBuf, JournalError> {
    let path = value.to_path();
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() > MAX_NATIVE_PATH || bytes.contains(&0) || components(&path, true).is_err() {
        return Err(JournalError::InvalidManifest);
    }
    Ok(path)
}

fn destination_path(
    root: &Path,
    operation_id: Uuid,
    index: usize,
    source: &Path,
) -> Result<PathBuf, JournalError> {
    let basename = source.file_name().ok_or(JournalError::InvalidManifest)?;
    Ok(root
        .join(operation_id.to_string())
        .join(index.to_string())
        .join(basename))
}

/// Reported result of an attempted move, supplied by a future trusted executor.
/// The journal itself cannot establish that a filesystem operation occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveOutcome {
    /// A move was verified and its filesystem metadata made durable.
    VerifiedMoved,
    /// Verified that the operation did not mutate the selected object.
    VerifiedNotMoved,
    /// Mutation, identity or durability could not be established.
    Unknown,
}

/// Durable item state; an intent without a verified result is uncertain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalItemState {
    /// No durable intent was recorded.
    Pending,
    /// Durable intent exists; outcome is not yet established.
    InFlight,
    /// Verified moved result was recorded.
    Moved,
    /// Verified non-mutation was recorded; later entries are not attempted.
    NotMoved,
    /// Explicit uncertain result; later entries are blocked.
    Uncertain,
}

/// Read-only operation disposition derived from the validated journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalStatus {
    /// A live journal has pending entries. This never authorizes restart.
    Pending,
    /// All selected entries have recorded verified moved results.
    Completed,
    /// Explicit stop or verified non-mutation ended the operation.
    Stopped,
    /// The operation is incomplete after reopening; never auto-resume.
    Interrupted,
    /// At least one attempted entry requires independent reconciliation.
    NeedsReconciliation,
}

/// Fail-closed journal errors. None conveys permission to retry a move.
#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    /// Frozen plan/request/manifest did not match.
    #[error("invalid cleanup journal manifest")]
    InvalidManifest,
    /// Private store path, ownership, mode or object boundary was invalid.
    #[error("invalid or overlapping private journal store")]
    InvalidStore,
    /// Existing file cannot be safely opened/created/locked.
    #[error("journal file unavailable or locked")]
    Unavailable,
    /// An event would violate ordering or terminal-state constraints.
    #[error("invalid journal transition")]
    InvalidTransition,
    /// An incomplete, oversized, corrupted or incompatible journal was found.
    #[error("invalid or incomplete cleanup journal; reconciliation required")]
    InvalidLog,
    /// A resource bound was exceeded.
    #[error("cleanup journal budget exceeded")]
    Budget,
    /// A failed append/sync means the durable outcome is unknown.
    #[error("journal persistence uncertain; stop and reconcile")]
    PersistenceUncertain,
    /// The previous read-only plan is no longer valid.
    #[error(transparent)]
    Preflight(#[from] PlanPreflightError),
    /// A filesystem boundary check failed.
    #[error(transparent)]
    Filesystem(#[from] FilesystemError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    Create { manifest: Manifest },
    MoveIntent { index: usize },
    MoveResult { index: usize, outcome: MoveOutcome },
    Stop,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    sequence: u64,
    previous: Option<String>,
    event: Event,
}

/// Validated metadata report. The historical paths and identities are not
/// authority and must be re-observed under fresh authorization for recovery.
pub struct JournalReport {
    manifest: Manifest,
    states: Vec<JournalItemState>,
    stopped: bool,
    reopened: bool,
    historical_sha256: Option<String>,
}

impl JournalReport {
    fn new(manifest: Manifest) -> Self {
        let states = vec![JournalItemState::Pending; manifest.items.len()];
        Self {
            manifest,
            states,
            stopped: false,
            reopened: false,
            historical_sha256: None,
        }
    }

    /// Stable operation identifier.
    pub fn operation_id(&self) -> Uuid {
        self.manifest.operation_id
    }

    /// Original descriptive report revision.
    pub fn report_revision(&self) -> u64 {
        self.manifest.report_revision
    }

    /// Original selected roots, for display and later separately authorized review.
    pub fn roots(&self) -> (PathBuf, PathBuf) {
        (
            self.manifest.source.path.to_path(),
            self.manifest.quarantine.path.to_path(),
        )
    }

    /// Recorded per-entry disposition. After restart, an unresolved intent
    /// is exposed as uncertain rather than a retryable pending entry.
    pub fn entries(
        &self,
    ) -> impl Iterator<Item = (usize, PathBuf, PathBuf, JournalItemState)> + '_ {
        self.manifest
            .items
            .iter()
            .zip(&self.states)
            .map(|(item, state)| {
                let state = if self.reopened && *state == JournalItemState::InFlight {
                    JournalItemState::Uncertain
                } else {
                    *state
                };
                (
                    item.index,
                    item.source.to_path(),
                    item.destination.to_path(),
                    state,
                )
            })
    }

    /// Derive operation status without relying on a separately saved summary.
    pub fn status(&self) -> JournalStatus {
        if self
            .states
            .iter()
            .any(|s| matches!(s, JournalItemState::InFlight | JournalItemState::Uncertain))
        {
            JournalStatus::NeedsReconciliation
        } else if self.states.iter().all(|s| *s == JournalItemState::Moved) {
            JournalStatus::Completed
        } else if self.stopped {
            JournalStatus::Stopped
        } else if self.reopened {
            JournalStatus::Interrupted
        } else {
            JournalStatus::Pending
        }
    }

    fn validate_event(&self, event: &Event) -> Result<(), JournalError> {
        if self.reopened || self.stopped {
            return Err(JournalError::InvalidTransition);
        }
        let first = self
            .states
            .iter()
            .position(|s| *s != JournalItemState::Moved)
            .ok_or(JournalError::InvalidTransition)?;
        let index = self.manifest.items[first].index;
        let valid = match event {
            Event::MoveIntent { index: requested } => {
                *requested == index && self.states[first] == JournalItemState::Pending
            }
            Event::MoveResult {
                index: requested, ..
            } => *requested == index && self.states[first] == JournalItemState::InFlight,
            Event::Stop => self.states[first] == JournalItemState::Pending,
            Event::Create { .. } => false,
        };
        if !valid {
            return Err(JournalError::InvalidTransition);
        }
        Ok(())
    }

    fn apply(&mut self, event: Event) {
        // The caller checked the transition against this exact state.
        match event {
            Event::MoveIntent { index } => {
                let pos = self
                    .manifest
                    .items
                    .iter()
                    .position(|item| item.index == index)
                    .unwrap();
                self.states[pos] = JournalItemState::InFlight;
            }
            Event::MoveResult { index, outcome } => {
                let pos = self
                    .manifest
                    .items
                    .iter()
                    .position(|item| item.index == index)
                    .unwrap();
                self.states[pos] = match outcome {
                    MoveOutcome::VerifiedMoved => JournalItemState::Moved,
                    MoveOutcome::VerifiedNotMoved => {
                        self.stopped = true;
                        JournalItemState::NotMoved
                    }
                    MoveOutcome::Unknown => {
                        self.stopped = true;
                        JournalItemState::Uncertain
                    }
                };
            }
            Event::Stop => self.stopped = true,
            Event::Create { .. } => unreachable!("validated transition"),
        }
    }
}

fn digest(payload: &[u8]) -> String {
    format!("{:x}", Sha256::digest(payload))
}

fn frame<T: Serialize>(record: &T) -> Result<(Vec<u8>, String), JournalError> {
    let payload = serde_json::to_vec(record).map_err(|_| JournalError::InvalidLog)?;
    let checksum = digest(&payload);
    let mut bytes = Vec::with_capacity(66 + payload.len());
    bytes.extend_from_slice(checksum.as_bytes());
    bytes.push(b' ');
    bytes.extend_from_slice(&payload);
    bytes.push(b'\n');
    if bytes.len() > MAX_JOURNAL_BYTES {
        return Err(JournalError::Budget);
    }
    Ok((bytes, checksum))
}

fn replay(bytes: &[u8], expected: Uuid) -> Result<JournalReport, JournalError> {
    if bytes.is_empty() || bytes.len() > MAX_JOURNAL_BYTES || !bytes.ends_with(b"\n") {
        return Err(JournalError::InvalidLog);
    }
    let mut previous = None;
    let mut report: Option<JournalReport> = None;
    for (sequence, line) in bytes[..bytes.len() - 1]
        .split(|&byte| byte == b'\n')
        .enumerate()
    {
        if sequence > MAX_JOURNAL_ITEMS * 2 + 1 || line.len() <= 65 || line[64] != b' ' {
            return Err(JournalError::InvalidLog);
        }
        let payload = &line[65..];
        let checksum = digest(payload);
        if checksum.as_bytes() != &line[..64] {
            return Err(JournalError::InvalidLog);
        }
        let record: Record =
            serde_json::from_slice(payload).map_err(|_| JournalError::InvalidLog)?;
        // The V1 wire format is exactly the writer's compact encoding.
        // This also rejects unknown nested legacy NativePath fields.
        if serde_json::to_vec(&record).map_err(|_| JournalError::InvalidLog)? != payload {
            return Err(JournalError::InvalidLog);
        }
        if record.version != VERSION
            || record.sequence != sequence as u64
            || record.previous != previous
        {
            return Err(JournalError::InvalidLog);
        }
        match (report.as_mut(), record.event) {
            (None, Event::Create { manifest })
                if sequence == 0 && manifest.operation_id == expected =>
            {
                manifest.validate().map_err(|_| JournalError::InvalidLog)?;
                report = Some(JournalReport::new(manifest));
            }
            (Some(report), event) => {
                report
                    .validate_event(&event)
                    .map_err(|_| JournalError::InvalidLog)?;
                report.apply(event);
            }
            _ => return Err(JournalError::InvalidLog),
        }
        previous = Some(checksum);
    }
    let mut report = report.ok_or(JournalError::InvalidLog)?;
    report.reopened = true;
    report.historical_sha256 = Some(digest(bytes));
    Ok(report)
}

// Each append must be acknowledged only after storage sync. A failed append
// may have written none, a prefix, or all bytes; never try it again.
trait Sink {
    fn append(&mut self, frame: &[u8]) -> Result<(), JournalError>;
}

struct Recorder<S> {
    sink: S,
    report: JournalReport,
    sequence: u64,
    previous: String,
    bytes: usize,
    poisoned: bool,
    expected_bytes: Sha256,
}

impl<S: Sink> Recorder<S> {
    fn start(mut sink: S, manifest: Manifest) -> Result<Self, JournalError> {
        manifest.validate()?;
        let (bytes, previous) = frame(&Record {
            version: VERSION,
            sequence: 0,
            previous: None,
            event: Event::Create {
                manifest: manifest.clone(),
            },
        })?;
        // Reserve all possible intent/result/stop frames before admitting
        // the manifest. A completed intent must never exhaust the log budget.
        let reserved = (manifest.items.len() * 2 + 1) * MAX_EVENT_FRAME_BYTES;
        if bytes.len() > MAX_JOURNAL_BYTES - reserved {
            return Err(JournalError::Budget);
        }
        sink.append(&bytes)?;
        Ok(Self {
            sink,
            report: JournalReport::new(manifest),
            sequence: 1,
            previous,
            bytes: bytes.len(),
            poisoned: false,
            expected_bytes: Sha256::new_with_prefix(&bytes),
        })
    }

    fn record(&mut self, event: Event) -> Result<(), JournalError> {
        if self.poisoned {
            return Err(JournalError::PersistenceUncertain);
        }
        self.report.validate_event(&event)?;
        let (bytes, checksum) = frame(&Record {
            version: VERSION,
            sequence: self.sequence,
            previous: Some(self.previous.clone()),
            event: event.clone(),
        })?;
        if bytes.len() > MAX_EVENT_FRAME_BYTES {
            self.poisoned = true;
            return Err(JournalError::PersistenceUncertain);
        }
        let total = self
            .bytes
            .checked_add(bytes.len())
            .filter(|&size| size <= MAX_JOURNAL_BYTES)
            .ok_or(JournalError::Budget)?;
        if self.sink.append(&bytes).is_err() {
            self.poisoned = true;
            return Err(JournalError::PersistenceUncertain);
        }
        self.expected_bytes.update(&bytes);
        self.report.apply(event);
        self.previous = checksum;
        self.sequence += 1;
        self.bytes = total;
        Ok(())
    }

    fn report(&self) -> Result<&JournalReport, JournalError> {
        if self.poisoned {
            Err(JournalError::PersistenceUncertain)
        } else {
            Ok(&self.report)
        }
    }
}

fn chain_overlaps(a: &AbsoluteChain, b: &AbsoluteChain) -> bool {
    a.path.starts_with(&b.path)
        || b.path.starts_with(&a.path)
        || a.dirs
            .iter()
            .any(|d| same_object(&d.identity, &b.root().identity))
        || b.dirs
            .iter()
            .any(|d| same_object(&d.identity, &a.root().identity))
}

fn same_object(a: &Identity, b: &Identity) -> bool {
    object_key(a) == object_key(b)
}

fn private_store(path: &Path) -> Result<AbsoluteChain, JournalError> {
    if path.parent().is_none() {
        return Err(JournalError::InvalidStore);
    }
    let chain = AbsoluteChain::open(path)?;
    let m = chain
        .root()
        .file
        .metadata()
        .map_err(|_| JournalError::InvalidStore)?;
    if m.uid() != geteuid().as_raw() || m.mode() & 0o7777 != 0o700 {
        return Err(JournalError::InvalidStore);
    }
    Ok(chain)
}

fn valid_file(file: &File) -> Result<(), JournalError> {
    let m = file.metadata().map_err(|_| JournalError::InvalidStore)?;
    if !m.is_file()
        || m.uid() != geteuid().as_raw()
        || m.mode() & 0o7777 != 0o600
        || m.nlink() != 1
        || m.len() > MAX_JOURNAL_BYTES as u64
    {
        return Err(JournalError::InvalidStore);
    }
    Ok(())
}

fn filename(id: Uuid) -> String {
    format!("{id}.journal-v1")
}

struct FileSink {
    store: AbsoluteChain,
    file: File,
    name: String,
    expected_len: u64,
}

impl Drop for FileSink {
    fn drop(&mut self) {
        // FileSink is constructed only after its own exclusive lock succeeds.
        // Unix flock belongs to the open file description, so a concurrent
        // fork may retain the lock briefly even after our descriptor closes.
        // End ownership explicitly before closing, including on error/unwind.
        // No further reads/writes occur through this owner after Drop begins.
        // If unlock fails, File still closes normally; later admission remains
        // fail-closed. Never unlock an independently owned lock or retry I/O.
        let _ = self.file.unlock();
    }
}

impl FileSink {
    fn check_live(&self) -> Result<(), JournalError> {
        self.store.revalidate()?;
        valid_file(&self.file)?;
        let actual = self
            .file
            .metadata()
            .map_err(|_| JournalError::InvalidStore)?;
        let dir = self
            .store
            .root()
            .file
            .metadata()
            .map_err(|_| JournalError::InvalidStore)?;
        if dir.uid() != geteuid().as_raw() || dir.mode() & 0o7777 != 0o700 {
            return Err(JournalError::InvalidStore);
        }
        let entry = fs::statat(
            &self.store.root().file,
            self.name.as_str(),
            AtFlags::SYMLINK_NOFOLLOW,
        )
        .map_err(|_| JournalError::InvalidStore)?;
        #[allow(clippy::unnecessary_cast, reason = "platform stat widths differ")]
        if (entry.st_dev as u64, entry.st_ino as u64) != (actual.dev(), actual.ino()) {
            return Err(JournalError::InvalidStore);
        }
        Ok(())
    }
}

impl Sink for FileSink {
    fn append(&mut self, bytes: &[u8]) -> Result<(), JournalError> {
        let mut write = || -> Result<(), JournalError> {
            self.check_live()?;
            if !self.name.ends_with(".retain-v1") {
                recovery::ensure_unsealed(self)?;
            }
            if self
                .file
                .metadata()
                .map_err(|_| JournalError::InvalidStore)?
                .len()
                != self.expected_len
            {
                return Err(JournalError::InvalidStore);
            }
            self.file
                .write_all(bytes)
                .and_then(|_| self.file.sync_all())
                .map_err(|_| JournalError::PersistenceUncertain)?;
            // Also sync the containing directory, including the initial
            // create-new entry. If a platform rejects sync, fail closed.
            self.store
                .root()
                .file
                .sync_all()
                .map_err(|_| JournalError::PersistenceUncertain)?;
            self.check_live()?;
            if !self.name.ends_with(".retain-v1") {
                recovery::ensure_unsealed(self)?;
            }
            let expected = self.expected_len + bytes.len() as u64;
            if self
                .file
                .metadata()
                .map_err(|_| JournalError::InvalidStore)?
                .len()
                != expected
            {
                return Err(JournalError::InvalidStore);
            }
            self.expected_len = expected;
            Ok(())
        };
        write().map_err(|_| JournalError::PersistenceUncertain)
    }
}

/// Fixed, trusted internal storage configuration. Construct at application
/// startup, not from an individual cleanup/IPC request. All three directory
/// chains stay pinned until this object is dropped. This is not a persistent
/// anti-rollback anchor or native file access grant.
pub struct ConfiguredJournalStore {
    active: AbsoluteChain,
    archive: AbsoluteChain,
    index: AbsoluteChain,
    binding: Option<binding::BoundStoreAnchor>,
}

impl ConfiguredJournalStore {
    // This unbound intermediate is never returned by a public constructor.
    // Existing fixture tests use it to exercise the pre-binding contracts.
    fn open(active: &Path, archive: &Path, index: &Path) -> Result<Self, JournalError> {
        let config = Self {
            active: private_store(active)?,
            archive: private_store(archive)?,
            index: private_store(index)?,
            binding: None,
        };
        if chain_overlaps(&config.active, &config.archive)
            || chain_overlaps(&config.active, &config.index)
            || chain_overlaps(&config.archive, &config.index)
        {
            return Err(JournalError::InvalidStore);
        }
        config.revalidate()?;
        Ok(config)
    }

    /// Recheck all pinned paths, identities and private directory modes.
    pub fn revalidate(&self) -> Result<(), JournalError> {
        for pinned in [&self.active, &self.archive, &self.index] {
            let current = private_store(&pinned.path)?;
            if !same_chain(&pinned.dirs, &current.dirs) {
                return Err(JournalError::InvalidStore);
            }
        }
        if let Some(binding) = &self.binding {
            binding.revalidate()?;
        }
        Ok(())
    }

    fn reopen(pinned: &AbsoluteChain) -> Result<AbsoluteChain, JournalError> {
        let current = private_store(&pinned.path)?;
        if !same_chain(&pinned.dirs, &current.dirs) {
            return Err(JournalError::InvalidStore);
        }
        Ok(current)
    }

    fn check_plan(&self, prepared: &PreparedCleanupPlan) -> Result<(), JournalError> {
        self.check_roots(&prepared.source, &prepared.quarantine)
    }

    fn check_roots(
        &self,
        source: &AbsoluteChain,
        quarantine: &AbsoluteChain,
    ) -> Result<(), JournalError> {
        self.revalidate()?;
        for pinned in [&self.active, &self.archive, &self.index]
            .into_iter()
            .chain(self.binding.iter().map(|binding| &binding.root))
        {
            if chain_overlaps(pinned, source) || chain_overlaps(pinned, quarantine) {
                return Err(JournalError::InvalidStore);
            }
        }
        Ok(())
    }

    fn check_unindexed(&self, id: Uuid) -> Result<(), JournalError> {
        self.revalidate()?;
        match fs::statat(
            &self.index.root().file,
            format!("{id}.archive-index-v1").as_str(),
            AtFlags::SYMLINK_NOFOLLOW,
        ) {
            Err(rustix::io::Errno::NOENT) => Ok(()),
            _ => Err(JournalError::Unavailable),
        }
    }
}

/// One live journal in the private storage domain. Never a write grant.
/// Existing journals can only be inspected through a read-only API.
/// A trusted future caller must perform native authorization and actual
/// filesystem checks independently before any mutation. No mutation API
/// is provided here.
pub struct DurableCleanupJournal(Recorder<FileSink>);

impl DurableCleanupJournal {
    fn create_in_store(
        store: AbsoluteChain,
        operation_id: Uuid,
        request: &CleanupRequest,
        prepared: &PreparedCleanupPlan,
        cancellation: &CancellationToken,
    ) -> Result<Self, JournalError> {
        prepared.revalidate(cancellation)?;
        let manifest = Manifest::from_prepared(prepared, request, operation_id)?;
        if chain_overlaps(&store, &prepared.source) || chain_overlaps(&store, &prepared.quarantine)
        {
            return Err(JournalError::InvalidStore);
        }
        if cancellation.is_cancelled() {
            return Err(PlanPreflightError::Cancelled.into());
        }
        let sink = create_file_sink(store, filename(operation_id), cancellation)?;
        Ok(Self(Recorder::start(sink, manifest)?))
    }

    /// Append and sync the next move intent. This records a planned attempt;
    /// it does not permit or perform the filesystem mutation.
    pub fn begin_move(&mut self, source_index: usize) -> Result<(), JournalError> {
        self.0.record(Event::MoveIntent {
            index: source_index,
        })
    }

    /// Record the separately observed result of the current intent.
    /// An uncertain/non-moved result stops this journal; an append or sync
    /// failure poisons it and stops all further operations.
    pub fn record_move_result(
        &mut self,
        source_index: usize,
        outcome: MoveOutcome,
    ) -> Result<(), JournalError> {
        self.0.record(Event::MoveResult {
            index: source_index,
            outcome,
        })
    }

    /// Record cancellation before the next intent, not during an in-flight move.
    pub fn stop(&mut self) -> Result<(), JournalError> {
        self.0.record(Event::Stop)
    }

    /// Inspect live durable state, or reject a poisoned writer.
    pub fn report(&self) -> Result<&JournalReport, JournalError> {
        self.0.report()
    }

    /// Open the exact historical operation read-only. An unresolved intent is
    /// uncertain; incomplete/corrupt logs fail closed. This never resumes or
    /// restores any object. The future recovery domain must obtain fresh consent.
    pub fn inspect_existing(
        store: &Path,
        operation_id: Uuid,
    ) -> Result<JournalReport, JournalError> {
        open_historical(operation_id, store)?.read_report(operation_id)
    }
}

// Shared private, create-new journal storage; never overwrite a receipt.
fn create_file_sink(
    store: AbsoluteChain,
    name: String,
    cancellation: &CancellationToken,
) -> Result<FileSink, JournalError> {
    // Serialize cooperating creators across operations. Never wait for an
    // existing receipt lock while holding the directory lock.
    let file = {
        let admission = inventory::StoreAdmission::lock(&store)?;
        admission.check_create(&name, cancellation)?;
        let fd = fs::openat(
            &store.root().file,
            name.as_str(),
            OFlags::RDWR
                | OFlags::APPEND
                | OFlags::CREATE
                | OFlags::EXCL
                | OFlags::NOFOLLOW
                | OFlags::CLOEXEC
                | OFlags::NONBLOCK,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| JournalError::Unavailable)?;
        let file = File::from(fd);
        valid_file(&file)?;
        file.try_lock().map_err(|_| JournalError::Unavailable)?;
        file
    };
    Ok(FileSink {
        store,
        file,
        name,
        expected_len: 0,
    })
}

// Retain the original exclusive lock across a recovery review. Never open
// a historical operation for append or truncate it.
fn open_historical(operation_id: Uuid, store: &Path) -> Result<FileSink, JournalError> {
    if operation_id.is_nil() {
        return Err(JournalError::InvalidManifest);
    }
    let store = private_store(store)?;
    let locked = open_file_sink(store, filename(operation_id))?;
    recovery::ensure_unsealed(&locked)?;
    Ok(locked)
}

fn open_file_sink(store: AbsoluteChain, name: String) -> Result<FileSink, JournalError> {
    let fd = fs::openat(
        &store.root().file,
        name.as_str(),
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(|_| JournalError::Unavailable)?;
    let file = File::from(fd);
    valid_file(&file)?;
    file.try_lock().map_err(|_| JournalError::Unavailable)?;
    let sink = FileSink {
        store,
        file,
        name,
        expected_len: 0,
    };
    Ok(sink)
}

impl FileSink {
    fn read_bytes(&self) -> Result<Vec<u8>, JournalError> {
        self.check_live()?;
        let before = self
            .file
            .metadata()
            .map_err(|_| JournalError::InvalidLog)?
            .len();
        let mut file = &self.file;
        file.seek(SeekFrom::Start(0))
            .map_err(|_| JournalError::InvalidLog)?;
        let mut bytes = Vec::new();
        file.take(MAX_JOURNAL_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| JournalError::InvalidLog)?;
        self.check_live()?;
        if bytes.len() as u64 != before
            || self
                .file
                .metadata()
                .map_err(|_| JournalError::InvalidLog)?
                .len()
                != before
        {
            return Err(JournalError::InvalidLog);
        }
        Ok(bytes)
    }

    fn read_report(&self, operation_id: Uuid) -> Result<JournalReport, JournalError> {
        recovery::ensure_unsealed(self)?;
        let report = self.read_retained_report(operation_id)?;
        recovery::ensure_unsealed(self)?;
        Ok(report)
    }

    // Only the dedicated retention inspector may read behind a seal.
    fn read_retained_report(&self, operation_id: Uuid) -> Result<JournalReport, JournalError> {
        replay(&self.read_bytes()?, operation_id)
    }
}

#[path = "filesystem_system_trash.rs"]
mod system_trash;
#[cfg(any(target_os = "macos", test))]
pub use system_trash::{
    SystemTrashBackend, SystemTrashContext, SystemTrashError, SystemTrashRequest,
};
pub use system_trash::{SystemTrashReport, SystemTrashState};

#[path = "filesystem_direct_execution.rs"]
mod direct_execution;
pub use direct_execution::{
    DirectExecutionError, LocalDirectorySelection, MAX_DIRECT_CLEANUP_ITEMS,
};

#[path = "filesystem_local_store.rs"]
mod local_store;

#[path = "filesystem_store_binding.rs"]
mod binding;

#[path = "filesystem_store_inventory.rs"]
mod inventory;
pub use inventory::{JournalStoreEntry, JournalStoreInventory, JournalStoreReceiptKind};

#[path = "filesystem_recovery.rs"]
mod recovery;
pub use recovery::{
    DurableArchiveIndex, DurableJournalArchive, DurableReconciliationReceipt, DurableRestoreReport,
    DurableRetentionSeal, ReconciliationAccessBackend, ReconciliationRequest,
    RecoveryAccessBackend, RecoveryContext, RecoveryCoordination, RecoveryDisposition,
    RecoveryEntryReview, RecoveryError, RecoveryLocation, RecoveryRequest, RecoveryReview,
    RestoreAccessBackend, RestoreAttempt, RestoreError, RestoreHistory, RestoreInFlight,
    RestoreOutcome, RestorePreview, RestoreRequest, RestoreState, RetentionAccessBackend,
    RetentionRequest, UncertainRestoreObservation,
};

#[cfg(test)]
#[path = "filesystem_journal_tests.rs"]
mod tests;
