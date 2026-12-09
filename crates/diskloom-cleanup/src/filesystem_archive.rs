//! Copy-only, bounded archive of a validated sealed journal history.
//! The archive target must be a separately provisioned trusted private
//! directory. No source/quarantine access, deletion or quota release.

use super::super::super::{
    CancellationToken, ConfiguredJournalStore, MAX_CONTINUATION_ATTEMPTS, MAX_JOURNAL_BYTES,
    MAX_RESTORE_HISTORY_BYTES, MAX_RETENTION_BYTES, chain_overlaps, digest,
    filename as move_filename, inventory::StoreAdmission, replay,
};
use super::super::{
    AbsoluteChain, FileSink, JournalError, LockedRestoreHistory, RecoveryError, RestoreState,
    object_key, open_file_sink, private_store, restore, restore_evidence,
};
use super::{DurableRetentionSeal, SealRecord, decode, no_observations, same_store};
use rustix::{
    fs::{self, AtFlags, Dir, FileType, Mode, OFlags},
    process::geteuid,
};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};
use uuid::Uuid;

const MAGIC: &[u8] = b"VOLSIFT-ARCHIVE-V1\n";
const MAX_PARTS: usize = MAX_CONTINUATION_ATTEMPTS as usize + 3;
const MAX_ARCHIVE_BYTES: usize = MAX_JOURNAL_BYTES
    + MAX_RESTORE_HISTORY_BYTES
    + MAX_RETENTION_BYTES
    + MAGIC.len()
    + 16
    + 4
    + MAX_PARTS * 4
    + 64;
const MAX_ARCHIVES: usize = (1024 * 1024 * 1024) / MAX_ARCHIVE_BYTES;

fn archive_name(id: Uuid) -> String {
    format!("{id}.archive-v1")
}

fn invalid() -> RecoveryError {
    JournalError::InvalidLog.into()
}

fn parse_name(name: &[u8]) -> Result<Uuid, RecoveryError> {
    let name = std::str::from_utf8(name).map_err(|_| invalid())?;
    let id = name.strip_suffix(".archive-v1").ok_or_else(invalid)?;
    let id = Uuid::parse_str(id).map_err(|_| invalid())?;
    if id.is_nil() || archive_name(id) != name {
        return Err(invalid());
    }
    Ok(id)
}

fn read_u32(bytes: &mut &[u8]) -> Result<usize, RecoveryError> {
    let value = take(bytes, 4)?;
    Ok(u32::from_be_bytes(value.try_into().map_err(|_| invalid())?) as usize)
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8], RecoveryError> {
    if count > bytes.len() {
        return Err(invalid());
    }
    let (head, rest) = bytes.split_at(count);
    *bytes = rest;
    Ok(head)
}

// Replay the original format; do not trust a summary or even a valid
// outer checksum alone. No temporary extraction or path traversal.
fn validate_bundle(
    bytes: &[u8],
    id: Uuid,
    cancellation: &CancellationToken,
) -> Result<SealRecord, RecoveryError> {
    Ok(validate_bundle_with_report(bytes, id, cancellation)?.0)
}

fn validate_bundle_with_report(
    bytes: &[u8],
    id: Uuid,
    cancellation: &CancellationToken,
) -> Result<(SealRecord, super::super::JournalReport), RecoveryError> {
    super::super::check_cancel(cancellation)?;
    if bytes.len() > MAX_ARCHIVE_BYTES || bytes.len() < MAGIC.len() + 16 + 4 + 64 {
        return Err(invalid());
    }
    let (mut data, checksum) = bytes.split_at(bytes.len() - 64);
    if digest(data).as_bytes() != checksum
        || take(&mut data, MAGIC.len())? != MAGIC
        || take(&mut data, 16)? != id.as_bytes()
        || id.is_nil()
    {
        return Err(invalid());
    }
    let count = read_u32(&mut data)?;
    if !(2..=MAX_PARTS).contains(&count) {
        return Err(invalid());
    }
    let move_size = read_u32(&mut data)?;
    if move_size == 0 || move_size > MAX_JOURNAL_BYTES {
        return Err(invalid());
    }
    let historical = replay(take(&mut data, move_size)?, id)?;
    let mut attempts: Vec<super::super::RestoreHistory> = Vec::new();
    let mut ids = HashSet::from([historical.manifest.request_id]);
    let mut indices = HashSet::new();
    let mut total = 0usize;
    for position in 0..count - 2 {
        super::super::check_cancel(cancellation)?;
        let size = read_u32(&mut data)?;
        total = total.checked_add(size).ok_or_else(invalid)?;
        if size == 0 || size > MAX_JOURNAL_BYTES || total > MAX_RESTORE_HISTORY_BYTES {
            return Err(invalid());
        }
        let part = take(&mut data, size)?;
        let report = match attempts.last() {
            None => restore::read_restore(part, &historical)?,
            Some(previous) => {
                if previous.state() != RestoreState::Restored {
                    return Err(invalid());
                }
                restore::read_continuation(
                    part,
                    &historical,
                    &restore::ContinuationBinding {
                        sequence: position as u8,
                        previous_sha256: previous.sha256().to_owned(),
                    },
                )?
            }
        };
        let evidence = restore_evidence(&report, part);
        // Match the original retained-history V1 compatibility semantics.
        // All continuation IDs and indices must be unique.
        if position == 0 {
            ids.insert(evidence.request_id);
            ids.insert(evidence.review_request_id);
            indices.insert(evidence.source_index);
        } else if !ids.insert(evidence.request_id)
            || !ids.insert(evidence.review_request_id)
            || !indices.insert(evidence.source_index)
        {
            return Err(invalid());
        }
        attempts.push(evidence);
    }
    let size = read_u32(&mut data)?;
    if size > MAX_RETENTION_BYTES {
        return Err(invalid());
    }
    let record = decode(take(&mut data, size)?)?;
    if !data.is_empty() {
        return Err(invalid());
    }
    record.validate_evidence(&historical, &attempts.iter().collect::<Vec<_>>())?;
    super::super::check_cancel(cancellation)?;
    Ok((record, historical))
}

fn append_part(bundle: &mut Vec<u8>, bytes: &[u8], limit: usize) -> Result<(), RecoveryError> {
    if bytes.is_empty()
        || bytes.len() > limit
        || bundle.len().saturating_add(bytes.len() + 4 + 64) > MAX_ARCHIVE_BYTES
    {
        return Err(JournalError::Budget.into());
    }
    bundle.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    bundle.extend_from_slice(bytes);
    Ok(())
}

fn check_directory(store: &AbsoluteChain) -> Result<(), RecoveryError> {
    store.revalidate()?;
    let m = store
        .root()
        .file
        .metadata()
        .map_err(|_| JournalError::InvalidStore)?;
    if !m.is_dir() || m.uid() != geteuid().as_raw() || m.mode() & 0o7777 != 0o700 {
        return Err(JournalError::InvalidStore.into());
    }
    Ok(())
}

fn check_file(store: &AbsoluteChain, name: &str, file: &File) -> Result<u64, RecoveryError> {
    check_directory(store)?;
    let m = file.metadata().map_err(|_| JournalError::InvalidStore)?;
    let stat = fs::statat(&store.root().file, name, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|_| JournalError::InvalidStore)?;
    #[allow(clippy::unnecessary_cast, reason = "platform stat widths differ")]
    if !m.is_file()
        || m.uid() != geteuid().as_raw()
        || m.mode() & 0o7777 != 0o600
        || m.nlink() != 1
        || m.len() > MAX_ARCHIVE_BYTES as u64
        || (stat.st_dev as u64, stat.st_ino as u64) != (m.dev(), m.ino())
        || m.dev() != store.root().identity.device
        || super::super::super::super::super::mount_marker(file)? != store.root().identity.mount
    {
        return Err(JournalError::InvalidStore.into());
    }
    Ok(m.len())
}

struct ArchiveFile<'a> {
    store: &'a AbsoluteChain,
    name: String,
    file: File,
}
impl Drop for ArchiveFile<'_> {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
impl ArchiveFile<'_> {
    fn read(&self) -> Result<Vec<u8>, RecoveryError> {
        self.read_bounded(MAX_ARCHIVE_BYTES)
    }

    fn read_bounded(&self, limit: usize) -> Result<Vec<u8>, RecoveryError> {
        let before = check_file(self.store, &self.name, &self.file)?;
        if before > limit as u64 {
            return Err(JournalError::Budget.into());
        }
        let mut file = &self.file;
        file.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid())?;
        if bytes.len() as u64 != before || check_file(self.store, &self.name, &self.file)? != before
        {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

fn open_archive<'a>(
    store: &'a AbsoluteChain,
    name: String,
    create: bool,
) -> Result<ArchiveFile<'a>, RecoveryError> {
    check_directory(store)?;
    let observed = if create {
        None
    } else {
        let stat = fs::statat(&store.root().file, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|_| JournalError::Unavailable)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(JournalError::InvalidStore.into());
        }
        Some(stat)
    };
    let flags = OFlags::NOFOLLOW
        | OFlags::CLOEXEC
        | OFlags::NONBLOCK
        | if create {
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL
        } else {
            OFlags::RDONLY
        };
    let file = File::from(
        fs::openat(
            &store.root().file,
            name.as_str(),
            flags,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| JournalError::Unavailable)?,
    );
    check_file(store, &name, &file)?;
    if let Some(stat) = observed {
        let metadata = file.metadata().map_err(|_| JournalError::InvalidStore)?;
        #[allow(clippy::unnecessary_cast, reason = "platform stat widths differ")]
        if (stat.st_dev as u64, stat.st_ino as u64) != (metadata.dev(), metadata.ino()) {
            return Err(JournalError::InvalidStore.into());
        }
    }
    file.try_lock().map_err(|_| JournalError::Unavailable)?;
    Ok(ArchiveFile { store, name, file })
}

// Distinct archive namespace and reservation; incomplete bundles count.
// Hold only the directory lock during admission, never wait for a file lock.
fn create_archive<'a>(
    store: &'a AbsoluteChain,
    id: Uuid,
    cancellation: &CancellationToken,
) -> Result<ArchiveFile<'a>, RecoveryError> {
    create_named(
        store,
        id,
        cancellation,
        MAX_ARCHIVES,
        MAX_ARCHIVE_BYTES,
        archive_name,
        parse_name,
    )
}

// Shared bounded admission for the separately provisioned archive and
// archive-index namespaces. Existing incomplete objects still count.
fn create_named<'a>(
    store: &'a AbsoluteChain,
    id: Uuid,
    cancellation: &CancellationToken,
    max_entries: usize,
    max_bytes: usize,
    name_for: fn(Uuid) -> String,
    parse: fn(&[u8]) -> Result<Uuid, RecoveryError>,
) -> Result<ArchiveFile<'a>, RecoveryError> {
    let _admission = StoreAdmission::lock(store)?;
    check_directory(store)?;
    let before = super::super::super::super::super::CandidateStamp::read(&store.root().file)?;
    let mut entries = Dir::read_from(&store.root().file).map_err(|_| JournalError::InvalidStore)?;
    let mut count = 0;
    while let Some(entry) = entries.read() {
        super::super::check_cancel(cancellation)?;
        let entry = entry.map_err(|_| JournalError::InvalidStore)?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        if count >= max_entries {
            return Err(JournalError::Budget.into());
        }
        let existing = parse(name)?;
        if existing == id {
            return Err(JournalError::Unavailable.into());
        }
        let name = name_for(existing);
        let stat = fs::statat(&store.root().file, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|_| JournalError::InvalidStore)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(invalid());
        }
        let file = File::from(
            fs::openat(
                &store.root().file,
                name.as_str(),
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                Mode::empty(),
            )
            .map_err(|_| JournalError::InvalidStore)?,
        );
        if check_file(store, &name, &file)? > max_bytes as u64 {
            return Err(JournalError::Budget.into());
        }
        let actual = file.metadata().map_err(|_| JournalError::InvalidStore)?;
        #[allow(clippy::unnecessary_cast, reason = "platform stat widths differ")]
        if (stat.st_dev as u64, stat.st_ino as u64) != (actual.dev(), actual.ino()) {
            return Err(JournalError::InvalidStore.into());
        }
        count += 1;
    }
    if count >= max_entries {
        return Err(JournalError::Budget.into());
    }
    if super::super::super::super::super::CandidateStamp::read(&store.root().file)? != before {
        return Err(JournalError::InvalidStore.into());
    }
    check_directory(store)?;
    super::super::check_cancel(cancellation)?;
    open_archive(store, name_for(id), true)
}

fn check_separation(
    active: &AbsoluteChain,
    archive: &AbsoluteChain,
    historical: &super::super::JournalReport,
) -> Result<(), RecoveryError> {
    if chain_overlaps(active, archive) {
        return Err(JournalError::InvalidStore.into());
    }
    for root in [&historical.manifest.source, &historical.manifest.quarantine] {
        let path = root.path.to_path();
        if archive.path.starts_with(&path)
            || path.starts_with(&archive.path)
            || archive
                .dirs
                .iter()
                .any(|dir| object_key(&dir.identity) == root.object)
        {
            return Err(JournalError::InvalidStore.into());
        }
    }
    Ok(())
}

fn source_bundle(
    locked: &FileSink,
    history: &LockedRestoreHistory,
    seal: &FileSink,
    expected: &DurableRetentionSeal,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>, RecoveryError> {
    let id = expected.operation_id();
    let mut bundle = Vec::new();
    bundle.extend_from_slice(MAGIC);
    bundle.extend_from_slice(id.as_bytes());
    let count = 2 + usize::from(history.file.is_some()) + history.continuation_files.len();
    bundle.extend_from_slice(&(count as u32).to_be_bytes());
    append_part(&mut bundle, &locked.read_bytes()?, MAX_JOURNAL_BYTES)?;
    for file in history.file.iter().chain(&history.continuation_files) {
        super::super::check_cancel(cancellation)?;
        append_part(&mut bundle, &file.read_bytes()?, MAX_JOURNAL_BYTES)?;
    }
    append_part(&mut bundle, &seal.read_bytes()?, MAX_RETENTION_BYTES)?;
    let checksum = digest(&bundle);
    bundle.extend_from_slice(checksum.as_bytes());
    if validate_bundle(&bundle, id, cancellation)? != expected.0 {
        return Err(invalid());
    }
    Ok(bundle)
}

/// A verified copy of sealed historical bytes, not deletion authority.
/// The digest must be retained independently to detect later replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableJournalArchive {
    seal: DurableRetentionSeal,
    sha256: String,
    logical_bytes: u64,
}
impl DurableJournalArchive {
    /// Maximum one archive bundle length, including encoding overhead.
    pub const MAX_BUNDLE_BYTES: usize = MAX_ARCHIVE_BYTES;
    /// Conservative count bound reserving a full bundle for each name.
    pub const MAX_BUNDLES: usize = MAX_ARCHIVES;

    /// Historical seal contained in the validated bundle.
    pub fn seal(&self) -> &DurableRetentionSeal {
        &self.seal
    }
    /// Digest of the entire bundle, including the trailing checksum.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    /// Observed bundle length.
    pub fn logical_bytes(&self) -> u64 {
        self.logical_bytes
    }

    /// Explicit copy to an independently provisioned, disjoint 0700 private
    /// archive directory in the pinned startup configuration.
    /// This API is not exposed through IPC or a user-file write grant.
    /// Existing names, even incomplete files, are never replaced.
    pub fn create(
        config: &ConfiguredJournalStore,
        expected: &DurableRetentionSeal,
        cancellation: &CancellationToken,
    ) -> Result<Self, RecoveryError> {
        super::super::check_cancel(cancellation)?;
        let id = expected.operation_id();
        config.revalidate()?;
        let locked = open_file_sink(
            ConfiguredJournalStore::reopen(&config.active)?,
            move_filename(id),
        )?;
        let historical = locked.read_retained_report(id)?;
        let history = LockedRestoreHistory::open_inner(&locked, &historical, true)?;
        LockedRestoreHistory::check_handle_budget(
            &locked,
            history.continuations.len() + usize::from(history.history.is_some()) + 1,
        )?;
        no_observations(&locked, &historical)?;
        let seal = open_file_sink(same_store(&locked)?, super::filename(id))?;
        let seal_bytes = seal.read_bytes()?;
        let record = decode(&seal_bytes)?;
        record.validate(&historical, &history)?;
        if record != expected.0 {
            return Err(invalid());
        }
        let destination = ConfiguredJournalStore::reopen(&config.archive)?;
        check_separation(&locked.store, &destination, &historical)?;
        check_separation(&locked.store, &config.index, &historical)?;
        if let Some(binding) = &config.binding {
            check_separation(&locked.store, &binding.root, &historical)?;
        }
        let bundle = source_bundle(&locked, &history, &seal, expected, cancellation)?;
        history.revalidate_inner(&locked, &historical, None, true)?;
        no_observations(&locked, &historical)?;
        if locked.read_retained_report(id)?.historical_sha256 != historical.historical_sha256
            || seal.read_bytes()? != seal_bytes
        {
            return Err(invalid());
        }
        check_separation(&locked.store, &destination, &historical)?;
        config.revalidate()?;
        let mut file = create_archive(&destination, id, cancellation)?;
        let mut persist = || -> Result<(), RecoveryError> {
            // Check identity before and after write. Do not resume an
            // interrupted write or remove a partial destination.
            if check_file(&destination, &file.name, &file.file)? != 0 {
                return Err(invalid());
            }
            file.file
                .write_all(&bundle)
                .and_then(|_| file.file.sync_all())
                .map_err(|_| JournalError::PersistenceUncertain)?;
            destination
                .root()
                .file
                .sync_all()
                .map_err(|_| JournalError::PersistenceUncertain)?;
            let readback = file.read()?;
            if readback != bundle || validate_bundle(&readback, id, cancellation)? != expected.0 {
                return Err(invalid());
            }
            history.revalidate_inner(&locked, &historical, None, true)?;
            no_observations(&locked, &historical)?;
            if locked.read_retained_report(id)?.historical_sha256 != historical.historical_sha256
                || seal.read_bytes()? != seal_bytes
            {
                return Err(invalid());
            }
            config.revalidate()?;
            Ok(())
        };
        persist().map_err(|_| JournalError::PersistenceUncertain)?;
        Ok(Self {
            seal: expected.clone(),
            sha256: digest(&bundle),
            logical_bytes: bundle.len() as u64,
        })
    }

    /// Verify a bundle without the active directory or source endpoints.
    /// Requires the independently retained exact whole-bundle digest.
    pub fn inspect_existing(
        archive: &Path,
        id: Uuid,
        expected_sha256: &str,
        cancellation: &CancellationToken,
    ) -> Result<Self, RecoveryError> {
        if id.is_nil() {
            return Err(RecoveryError::InvalidRequest);
        }
        super::super::check_cancel(cancellation)?;
        let store = private_store(archive)?;
        let file = open_archive(&store, archive_name(id), false)?;
        let bytes = file.read()?;
        let sha256 = digest(&bytes);
        if sha256 != expected_sha256 {
            return Err(invalid());
        }
        let seal = DurableRetentionSeal(validate_bundle(&bytes, id, cancellation)?);
        if file.read()? != bytes {
            return Err(invalid());
        }
        Ok(Self {
            seal,
            sha256,
            logical_bytes: bytes.len() as u64,
        })
    }
}

#[path = "filesystem_archive_index.rs"]
mod index;
pub use index::DurableArchiveIndex;
