//! Bounded private journal namespace discovery and global creation admission.
//! Names and lengths are descriptive metadata, not validated receipt contents,
//! current source observations or authority. This dedicated directory excludes
//! the separate legacy receipt store.

use super::super::super::{CandidateStamp, mount_marker};
use super::{
    AbsoluteChain, CancellationToken, JournalError, MAX_CONTINUATION_ATTEMPTS, MAX_JOURNAL_BYTES,
    MAX_OBSERVATION_BYTES, MAX_RESTORE_HISTORY_BYTES, MAX_RETENTION_BYTES, PlanPreflightError,
    private_store, valid_file,
};
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags};
use rustix::process::geteuid;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::File,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
};
use uuid::Uuid;

// Reserve every admitted operation's entire future logical envelope, rather
// than charging only bytes already written. Recovery does not compete with
// new operations for quota. Incomplete logs are charged; no automatic reclaim.
const OPERATION_RESERVATION: u64 =
    (MAX_JOURNAL_BYTES + MAX_RESTORE_HISTORY_BYTES + MAX_OBSERVATION_BYTES + MAX_RETENTION_BYTES)
        as u64;
const MAX_RESERVED_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_DISCOVERY_ENTRIES: usize = 1024;

/// Canonical filename category only. Discovery does not validate payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JournalStoreReceiptKind {
    /// Original V1 move journal.
    Move,
    /// Native system Trash intent and observation; never a quarantine restore journal.
    SystemTrash,
    /// Original V1 restore attempt.
    RestoreV1,
    /// Bounded V2 restore sequence.
    RestoreV2(u8),
    /// V1 uncertain observation.
    ObservationV1,
    /// Observation of the specified V2 uncertain attempt.
    ObservationV2(u8),
    /// Immutable retention seal; never an authorization or deletion permit.
    RetentionSeal,
}

impl JournalStoreReceiptKind {
    fn max_bytes(self) -> u64 {
        match self {
            Self::ObservationV1 | Self::ObservationV2(_) => MAX_OBSERVATION_BYTES as u64,
            Self::RetentionSeal => MAX_RETENTION_BYTES as u64,
            _ => MAX_JOURNAL_BYTES as u64,
        }
    }
}

/// One canonical, securely opened file observed during bounded discovery.
/// A zero-length or invalid JSON file still consumes the reservation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalStoreEntry {
    operation_id: Uuid,
    kind: JournalStoreReceiptKind,
    logical_bytes: u64,
}

impl JournalStoreEntry {
    /// Operation UUID encoded in the filename, not authenticated data.
    pub fn operation_id(&self) -> Uuid {
        self.operation_id
    }
    /// Receipt category encoded in the canonical filename.
    pub fn kind(&self) -> JournalStoreReceiptKind {
        self.kind
    }
    /// Observed file length, not allocated filesystem blocks.
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }
}

/// Read-only bounded metadata inventory, sorted by operation UUID and kind.
/// Existing appends may run concurrently; lengths are individual observations,
/// not an atomic content snapshot. Reservation is independent of these lengths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalStoreInventory {
    entries: Vec<JournalStoreEntry>,
    operation_count: usize,
    logical_bytes: u64,
    namespace_consistent: bool,
}

impl JournalStoreInventory {
    /// Fixed complete-operation logical-byte envelope.
    pub const OPERATION_RESERVATION_BYTES: u64 = OPERATION_RESERVATION;
    /// Maximum sum of reservations in one dedicated private store.
    pub const RESERVED_BYTES_LIMIT: u64 = MAX_RESERVED_BYTES;
    /// Maximum number of immediate non-dot entries examined.
    pub const DISCOVERY_ENTRY_LIMIT: usize = MAX_DISCOVERY_ENTRIES;

    /// Inspect an existing store without creating, deleting, following links,
    /// opening source/quarantine roots, or replaying payloads.
    /// Busy admissions, unknown names and insecure objects fail closed;
    /// recognized orphaned/gapped namespaces are reported as inconsistent.
    pub fn inspect_existing(
        store: &Path,
        cancellation: &CancellationToken,
    ) -> Result<Self, JournalError> {
        let store = private_store(store)?;
        let admission = StoreAdmission::lock(&store)?;
        admission.scan(cancellation)
    }
    /// Recognized metadata entries, including incomplete zero-byte files.
    pub fn entries(&self) -> &[JournalStoreEntry] {
        &self.entries
    }
    /// Distinct operation UUIDs, including structurally orphaned names.
    pub fn operation_count(&self) -> usize {
        self.operation_count
    }
    /// Sum of observed logical lengths, not disk blocks or reservations.
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }
    /// Conservative reservation for every distinct operation.
    pub fn reserved_bytes(&self) -> u64 {
        self.operation_count as u64 * OPERATION_RESERVATION
    }
    /// Whether recognized names form coherent namespaces and observed restore
    /// lengths fit their per-op limit. Not proof of valid payloads or outcomes.
    pub fn namespace_consistent(&self) -> bool {
        self.namespace_consistent
    }
    /// Whether reservations fit the global bound. Not an admission permit.
    pub fn within_quota(&self) -> bool {
        self.reserved_bytes() <= MAX_RESERVED_BYTES
    }
}

fn parse_name(name: &[u8]) -> Result<(Uuid, JournalStoreReceiptKind), JournalError> {
    use JournalStoreReceiptKind::{Move, ObservationV1, ObservationV2, RestoreV1, RestoreV2};
    let name = std::str::from_utf8(name).map_err(|_| JournalError::InvalidStore)?;
    let (id, suffix) = name.split_once('.').ok_or(JournalError::InvalidStore)?;
    let operation = Uuid::parse_str(id).map_err(|_| JournalError::InvalidStore)?;
    if operation.is_nil() || operation.to_string() != id {
        return Err(JournalError::InvalidStore);
    }
    let sequence = |suffix: &str| {
        let n = suffix
            .parse::<u8>()
            .map_err(|_| JournalError::InvalidStore)?;
        if !(1..=MAX_CONTINUATION_ATTEMPTS).contains(&n) || format!("{n:02}") != suffix {
            return Err(JournalError::InvalidStore);
        }
        Ok(n)
    };
    let kind = match suffix {
        "journal-v1" => Move,
        "trash-v1" => JournalStoreReceiptKind::SystemTrash,
        "restore-v1" => RestoreV1,
        "reconcile-v1" => ObservationV1,
        "retain-v1" => JournalStoreReceiptKind::RetentionSeal,
        _ => {
            if let Some(n) = suffix.strip_prefix("restore-next-v2-") {
                RestoreV2(sequence(n)?)
            } else if let Some(n) = suffix.strip_prefix("reconcile-next-v2-") {
                ObservationV2(sequence(n)?)
            } else {
                return Err(JournalError::InvalidStore);
            }
        }
    };
    Ok((operation, kind))
}

#[derive(Default)]
struct OperationNames {
    kinds: BTreeSet<JournalStoreReceiptKind>,
    restore_bytes: u64,
}

impl OperationNames {
    fn add(&mut self, entry: &JournalStoreEntry) -> Result<(), JournalError> {
        if !self.kinds.insert(entry.kind) {
            return Err(JournalError::InvalidStore);
        }
        if matches!(
            entry.kind,
            JournalStoreReceiptKind::RestoreV1 | JournalStoreReceiptKind::RestoreV2(_)
        ) {
            self.restore_bytes = self
                .restore_bytes
                .checked_add(entry.logical_bytes)
                .ok_or(JournalError::Budget)?;
        }
        Ok(())
    }

    fn consistent(&self) -> bool {
        use JournalStoreReceiptKind::{Move, ObservationV1, ObservationV2, RestoreV1, RestoreV2};
        if self.kinds.contains(&JournalStoreReceiptKind::SystemTrash) {
            return self.kinds.len() == 1;
        }
        if !self.kinds.contains(&Move) || self.restore_bytes > MAX_RESTORE_HISTORY_BYTES as u64 {
            return false;
        }
        let first = self.kinds.contains(&RestoreV1);
        let mut last = 0;
        for sequence in 1..=MAX_CONTINUATION_ATTEMPTS {
            if self.kinds.contains(&RestoreV2(sequence)) {
                if !first || sequence != last + 1 {
                    return false;
                }
                last = sequence;
            }
        }
        if self.kinds.contains(&JournalStoreReceiptKind::RetentionSeal)
            && self
                .kinds
                .iter()
                .any(|kind| matches!(kind, ObservationV1 | ObservationV2(_)))
        {
            return false;
        }
        if self.kinds.contains(&ObservationV1) && (!first || last != 0) {
            return false;
        }
        for sequence in 1..=MAX_CONTINUATION_ATTEMPTS {
            if self.kinds.contains(&ObservationV2(sequence)) && sequence != last {
                return false;
            }
        }
        true
    }
}

fn summarize(mut entries: Vec<JournalStoreEntry>) -> Result<JournalStoreInventory, JournalError> {
    entries.sort_by_key(|entry| (entry.operation_id, entry.kind));
    let mut groups: BTreeMap<Uuid, OperationNames> = BTreeMap::new();
    let mut logical_bytes = 0u64;
    for entry in &entries {
        groups.entry(entry.operation_id).or_default().add(entry)?;
        logical_bytes = logical_bytes
            .checked_add(entry.logical_bytes)
            .ok_or(JournalError::Budget)?;
    }
    Ok(JournalStoreInventory {
        entries,
        operation_count: groups.len(),
        logical_bytes,
        namespace_consistent: groups.values().all(OperationNames::consistent),
    })
}

fn check_cancel(cancellation: &CancellationToken) -> Result<(), JournalError> {
    if cancellation.is_cancelled() {
        Err(PlanPreflightError::Cancelled.into())
    } else {
        Ok(())
    }
}

fn check_store(store: &AbsoluteChain) -> Result<(), JournalError> {
    store.revalidate()?;
    let m = store
        .root()
        .file
        .metadata()
        .map_err(|_| JournalError::InvalidStore)?;
    if !m.is_dir() || m.uid() != geteuid().as_raw() || m.mode() & 0o7777 != 0o700 {
        return Err(JournalError::InvalidStore);
    }
    Ok(())
}

// Directory lock, not a persistent auxiliary lockfile. Cooperating creators
// hold it through enumeration, quota admission and O_EXCL creation. Never
// hold it while waiting for existing file locks, callbacks or result appends.
pub(super) struct StoreAdmission<'a> {
    store: &'a AbsoluteChain,
}

impl Drop for StoreAdmission<'_> {
    fn drop(&mut self) {
        let _ = self.store.root().file.unlock();
    }
}

impl<'a> StoreAdmission<'a> {
    pub(super) fn lock(store: &'a AbsoluteChain) -> Result<Self, JournalError> {
        check_store(store)?;
        store
            .root()
            .file
            .try_lock()
            .map_err(|_| JournalError::Unavailable)?;
        Ok(Self { store })
    }

    fn scan(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<JournalStoreInventory, JournalError> {
        check_cancel(cancellation)?;
        check_store(self.store)?;
        let root = self.store.root();
        let before = CandidateStamp::read(&root.file)?;
        let mut stream = Dir::read_from(&root.file).map_err(|_| JournalError::InvalidStore)?;
        let mut entries = Vec::new();
        while let Some(entry) = stream.read() {
            check_cancel(cancellation)?;
            let entry = entry.map_err(|_| JournalError::InvalidStore)?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            if entries.len() == MAX_DISCOVERY_ENTRIES {
                return Err(JournalError::Budget);
            }
            if name.is_empty() || name.contains(&b'/') {
                return Err(JournalError::InvalidStore);
            }
            let (operation_id, kind) = parse_name(name)?;
            let name = OsStr::from_bytes(name);
            let observed = fs::statat(&root.file, name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|_| JournalError::InvalidStore)?;
            if FileType::from_raw_mode(observed.st_mode) != FileType::RegularFile {
                return Err(JournalError::InvalidStore);
            }
            // Only one temporary descriptor at a time; no payload lock.
            // Count live writers without reading their unfinished bytes.
            let fd = fs::openat(
                &root.file,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| JournalError::InvalidStore)?;
            let file = File::from(fd);
            valid_file(&file)?;
            let m = file.metadata().map_err(|_| JournalError::InvalidStore)?;
            #[allow(clippy::unnecessary_cast, reason = "platform stat widths differ")]
            if (observed.st_dev as u64, observed.st_ino as u64) != (m.dev(), m.ino())
                || m.dev() != root.identity.device
                || mount_marker(&file)? != root.identity.mount
                || m.len() > kind.max_bytes()
            {
                return Err(JournalError::InvalidStore);
            }
            entries.push(JournalStoreEntry {
                operation_id,
                kind,
                logical_bytes: m.len(),
            });
        }
        // Namespace changes invalidate discovery. This is not a defense
        // against a hostile same-UID process racing the last check.
        if CandidateStamp::read(&root.file)? != before {
            return Err(JournalError::InvalidStore);
        }
        check_store(self.store)?;
        check_cancel(cancellation)?;
        summarize(entries)
    }

    pub(super) fn check_create(
        &self,
        name: &str,
        cancellation: &CancellationToken,
    ) -> Result<(), JournalError> {
        let (operation_id, kind) = parse_name(name.as_bytes())?;
        let mut inventory = self.scan(cancellation)?;
        if !inventory.namespace_consistent() {
            return Err(JournalError::InvalidLog);
        }
        if inventory.entries.iter().any(|entry| {
            entry.operation_id == operation_id
                && (entry.kind == kind || entry.kind == JournalStoreReceiptKind::RetentionSeal)
        }) {
            return Err(JournalError::Unavailable);
        }
        if inventory.entries.len() == MAX_DISCOVERY_ENTRIES {
            return Err(JournalError::Budget);
        }
        inventory.entries.push(JournalStoreEntry {
            operation_id,
            kind,
            logical_bytes: 0,
        });
        let prospective = summarize(inventory.entries)?;
        if !prospective.namespace_consistent() {
            return Err(JournalError::InvalidLog);
        }
        if !prospective.within_quota() {
            return Err(JournalError::Budget);
        }
        check_store(self.store)?;
        check_cancel(cancellation)?;
        Ok(())
    }
}
