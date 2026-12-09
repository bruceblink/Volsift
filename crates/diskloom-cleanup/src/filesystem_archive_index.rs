//! Independent local archive identity registry. No reclamation permission.
//! A trusted caller must consistently provision the same index directory;
//! this is not an external anti-rollback or cryptographic authentication anchor.

use super::super::super::super::super::PreparedCleanupPlan;
use super::super::super::super::{ConfiguredJournalStore, DurableCleanupJournal, frame};
use super::{
    AbsoluteChain, CancellationToken, DurableJournalArchive, DurableRetentionSeal, JournalError,
    RecoveryError, StoreAdmission, archive_name, chain_overlaps, check_directory, check_file,
    check_separation, create_named, digest, invalid, open_archive, private_store,
    validate_bundle_with_report,
};
use crate::access::CleanupRequest;
use rustix::fs::{self, AtFlags};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path};
use uuid::Uuid;

const MAX_INDEX_BYTES: usize = 2048;
const MAX_INDEX_ENTRIES: usize = 4096;

fn index_name(id: Uuid) -> String {
    format!("{id}.archive-index-v1")
}

fn parse_name(name: &[u8]) -> Result<Uuid, RecoveryError> {
    let name = std::str::from_utf8(name).map_err(|_| invalid())?;
    let id = name.strip_suffix(".archive-index-v1").ok_or_else(invalid)?;
    let id = Uuid::parse_str(id).map_err(|_| invalid())?;
    if id.is_nil() || index_name(id) != name {
        return Err(invalid());
    }
    Ok(id)
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndexRecord {
    version: u32,
    operation_id: Uuid,
    archive_sha256: String,
    archive_bytes: u64,
    move_sha256: String,
    seal_sha256: String,
    seal_session_id: Uuid,
    seal_request_id: Uuid,
}

impl IndexRecord {
    fn from_archive(archive: &DurableJournalArchive) -> Result<Self, RecoveryError> {
        let seal = archive.seal();
        let key = seal.request_key();
        let record = Self {
            version: 1,
            operation_id: seal.operation_id(),
            archive_sha256: archive.sha256().to_owned(),
            archive_bytes: archive.logical_bytes(),
            move_sha256: seal.move_sha256().to_owned(),
            seal_sha256: digest(&frame(&seal.0)?.0),
            seal_session_id: key.session_id,
            seal_request_id: key.request_id,
        };
        record.validate(record.operation_id)?;
        Ok(record)
    }

    fn validate(&self, id: Uuid) -> Result<(), RecoveryError> {
        if self.version != 1
            || id.is_nil()
            || self.operation_id != id
            || !is_digest(&self.archive_sha256)
            || !is_digest(&self.move_sha256)
            || !is_digest(&self.seal_sha256)
            || self.archive_bytes == 0
            || self.archive_bytes > DurableJournalArchive::MAX_BUNDLE_BYTES as u64
            || self.seal_session_id.is_nil()
            || self.seal_request_id.is_nil()
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn decode(bytes: &[u8], id: Uuid) -> Result<IndexRecord, RecoveryError> {
    if bytes.len() <= 66
        || bytes.len() > MAX_INDEX_BYTES
        || bytes[64] != b' '
        || !bytes.ends_with(b"\n")
        || bytes[..bytes.len() - 1].contains(&b'\n')
    {
        return Err(invalid());
    }
    let record: IndexRecord =
        serde_json::from_slice(&bytes[65..bytes.len() - 1]).map_err(|_| invalid())?;
    record.validate(id)?;
    if frame(&record)?.0 != bytes {
        return Err(invalid());
    }
    Ok(record)
}

// Presence blocks reuse even if the index record is invalid, partial or a
// dangling link. The caller must retain the directory lock across admission.
fn ensure_unused(store: &AbsoluteChain, id: Uuid) -> Result<(), JournalError> {
    if id.is_nil() {
        return Err(JournalError::InvalidManifest);
    }
    store.revalidate()?;
    match fs::statat(
        &store.root().file,
        index_name(id).as_str(),
        AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        _ => Err(JournalError::Unavailable),
    }
}

/// Independently persisted exact archive identity. The record is not a
/// reclamation permit or a proof of current filesystem state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableArchiveIndex(IndexRecord);

impl DurableArchiveIndex {
    /// Maximum size of an index record.
    pub const MAX_RECORD_BYTES: usize = MAX_INDEX_BYTES;
    /// Maximum number of reserved UUID names in the dedicated index.
    pub const MAX_RECORDS: usize = MAX_INDEX_ENTRIES;
    /// Operation whose archived identity is retained.
    pub fn operation_id(&self) -> Uuid {
        self.0.operation_id
    }
    /// Exact independently recorded whole-bundle SHA-256.
    pub fn archive_sha256(&self) -> &str {
        &self.0.archive_sha256
    }
    /// Recorded bundle logical length.
    pub fn archive_bytes(&self) -> u64 {
        self.0.archive_bytes
    }
    /// Exact retained move log SHA-256.
    pub fn move_sha256(&self) -> &str {
        &self.0.move_sha256
    }
    /// SHA-256 of the exact canonical retention seal frame.
    pub fn seal_sha256(&self) -> &str {
        &self.0.seal_sha256
    }

    /// Explicitly register a verified archive in a third, separately
    /// provisioned private directory. No original bytes or quota released.
    /// The caller supplies the pinned trusted startup configuration. Registration
    /// checks the live sealed history and holds the archive file lock through
    /// create-new, synchronization, readback and repeat verification.
    pub fn register(
        config: &ConfiguredJournalStore,
        expected: &DurableJournalArchive,
        cancellation: &CancellationToken,
    ) -> Result<Self, RecoveryError> {
        super::super::super::check_cancel(cancellation)?;
        let id = expected.seal().operation_id();
        config.revalidate()?;
        let active_store = ConfiguredJournalStore::reopen(&config.active)?;
        let archive_store = ConfiguredJournalStore::reopen(&config.archive)?;
        let index_store = ConfiguredJournalStore::reopen(&config.index)?;
        if DurableRetentionSeal::inspect_existing(&active_store.path, id)? != *expected.seal() {
            return Err(invalid());
        }
        config.revalidate()?;
        let archive_file = open_archive(&archive_store, archive_name(id), false)?;
        let bytes = archive_file.read()?;
        if digest(&bytes) != expected.sha256() || bytes.len() as u64 != expected.logical_bytes() {
            return Err(invalid());
        }
        let (seal, historical) = validate_bundle_with_report(&bytes, id, cancellation)?;
        if seal != expected.seal().0 {
            return Err(invalid());
        }
        check_separation(&active_store, &index_store, &historical)?;
        if let Some(binding) = &config.binding {
            check_separation(&active_store, &binding.root, &historical)?;
        }
        check_separation(&active_store, &archive_store, &historical)?;
        check_directory(&active_store)?;
        let record = IndexRecord::from_archive(expected)?;
        let (record_bytes, _) = frame(&record)?;
        if record_bytes.len() > MAX_INDEX_BYTES {
            return Err(JournalError::Budget.into());
        }
        if archive_file.read()? != bytes {
            return Err(invalid());
        }

        config.revalidate()?;
        let mut file = create_named(
            &index_store,
            id,
            cancellation,
            MAX_INDEX_ENTRIES,
            MAX_INDEX_BYTES,
            index_name,
            parse_name,
        )?;
        let mut persist = || -> Result<(), RecoveryError> {
            if check_file(&index_store, &file.name, &file.file)? != 0 {
                return Err(invalid());
            }
            file.file
                .write_all(&record_bytes)
                .and_then(|_| file.file.sync_all())
                .map_err(|_| JournalError::PersistenceUncertain)?;
            index_store
                .root()
                .file
                .sync_all()
                .map_err(|_| JournalError::PersistenceUncertain)?;
            let readback = file.read_bounded(MAX_INDEX_BYTES)?;
            if readback != record_bytes
                || decode(&readback, id)? != record
                || archive_file.read()? != bytes
            {
                return Err(invalid());
            }
            config.revalidate()?;
            super::super::super::check_cancel(cancellation)?;
            Ok(())
        };
        persist().map_err(|_| JournalError::PersistenceUncertain)?;
        Ok(Self(record))
    }

    /// Verify only the canonical index record, independently of the bundle.
    /// A valid record is not evidence that the archive is still available.
    pub fn inspect_existing(
        index: &Path,
        id: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<Self, RecoveryError> {
        if id.is_nil() {
            return Err(RecoveryError::InvalidRequest);
        }
        super::super::super::check_cancel(cancellation)?;
        let store = private_store(index)?;
        let file = open_archive(&store, index_name(id), false)?;
        let bytes = file.read_bounded(MAX_INDEX_BYTES)?;
        let record = decode(&bytes, id)?;
        if file.read_bounded(MAX_INDEX_BYTES)? != bytes {
            return Err(invalid());
        }
        super::super::super::check_cancel(cancellation)?;
        Ok(Self(record))
    }

    /// Verify the exact archived history using the independently stored
    /// index, without opening the active directory or user roots.
    pub fn verify_archive(
        index: &Path,
        archive: &Path,
        id: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<DurableJournalArchive, RecoveryError> {
        if id.is_nil() {
            return Err(RecoveryError::InvalidRequest);
        }
        super::super::super::check_cancel(cancellation)?;
        let index_store = private_store(index)?;
        let archive_store = private_store(archive)?;
        if chain_overlaps(&index_store, &archive_store) {
            return Err(JournalError::InvalidStore.into());
        }
        // Both locks are nonblocking; an existing index is never opened for writing.
        let index_file = open_archive(&index_store, index_name(id), false)?;
        let index_bytes = index_file.read_bounded(MAX_INDEX_BYTES)?;
        let record = decode(&index_bytes, id)?;
        let archive_file = open_archive(&archive_store, archive_name(id), false)?;
        let archive_bytes = archive_file.read()?;
        if archive_bytes.len() as u64 != record.archive_bytes
            || digest(&archive_bytes) != record.archive_sha256
        {
            return Err(invalid());
        }
        let (seal, historical) = validate_bundle_with_report(&archive_bytes, id, cancellation)?;
        check_separation(&archive_store, &index_store, &historical)?;
        let verified = DurableJournalArchive {
            seal: DurableRetentionSeal(seal),
            sha256: record.archive_sha256.clone(),
            logical_bytes: record.archive_bytes,
        };
        if IndexRecord::from_archive(&verified)? != record
            || index_file.read_bounded(MAX_INDEX_BYTES)? != index_bytes
            || archive_file.read()? != archive_bytes
        {
            return Err(invalid());
        }
        super::super::super::check_cancel(cancellation)?;
        Ok(verified)
    }
}

impl DurableCleanupJournal {
    /// The only public move-journal creation entry point. Use a pinned
    /// trusted startup configuration; no per-request index path is accepted.
    /// Surviving index names, including corrupt or incomplete records,
    /// block UUID reuse. No native write permission is granted.
    pub fn create(
        config: &ConfiguredJournalStore,
        operation_id: Uuid,
        request: &CleanupRequest,
        prepared: &PreparedCleanupPlan,
        cancellation: &CancellationToken,
    ) -> Result<Self, JournalError> {
        config.check_plan(prepared)?;
        let index_store = ConfiguredJournalStore::reopen(&config.index)?;
        let active_store = ConfiguredJournalStore::reopen(&config.active)?;
        let _admission = StoreAdmission::lock(&index_store)?;
        ensure_unused(&index_store, operation_id)?;
        config.revalidate()?;
        let journal =
            Self::create_in_store(active_store, operation_id, request, prepared, cancellation)?;
        config.revalidate()?;
        ensure_unused(&index_store, operation_id)?;
        Ok(journal)
    }
}
