//! Independently confirmed retention seal for a completely accounted operation.
//! No archive transfer, deletion, quota release, or production write grant.
//! Historical checksums are not an external trust anchor.

use super::super::{
    JournalStatus, MAX_RETENTION_BYTES, Sink, create_file_sink, filename as move_filename, frame,
};
use super::{
    CancellationToken, CleanupAccessError, CleanupSession, FileSink, FinalDecision, JournalError,
    JournalItemState, JournalReport, LockedRestoreHistory, RecoveryAccessBackend,
    RecoveryDisposition, RecoveryError, RecoveryRequest, RecoveryReview, RequestKey, RestoreState,
    open_file_sink, private_store, probe_with, sidecar_present,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

fn filename(operation_id: Uuid) -> String {
    format!("{operation_id}.retain-v1")
}

// Presence alone is a fail-closed barrier, including incomplete or aliased
// seals. Only the dedicated inspector may read the sealed history.
pub(in super::super) fn ensure_unsealed(locked: &FileSink) -> Result<(), JournalError> {
    // The move name is canonical and generated internally.
    let (id, _) = locked
        .name
        .split_once('.')
        .ok_or(JournalError::InvalidLog)?;
    let id = Uuid::parse_str(id).map_err(|_| JournalError::InvalidLog)?;
    locked.check_live()?;
    match rustix::fs::statat(
        &locked.store.root().file,
        filename(id).as_str(),
        rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        _ => Err(JournalError::Unavailable),
    }
}

fn eligible_review(review: &RecoveryReview) -> bool {
    !review.entries().is_empty()
        && review.entries().iter().all(|entry| {
            matches!(
                (
                    entry.recorded_state,
                    entry.recorded_restore,
                    entry.disposition
                ),
                (
                    JournalItemState::Moved,
                    Some(RestoreState::Restored),
                    RecoveryDisposition::ObservedRestored
                ) | (
                    JournalItemState::Pending | JournalItemState::NotMoved,
                    None,
                    RecoveryDisposition::ObservedAtSource
                )
            )
        })
}

/// Explicit new review to close one historically terminal, currently
/// accounted operation for retention. It cannot authorize reclamation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionRequest {
    authorization: RecoveryRequest,
    prior: RecoveryReview,
}

impl RetentionRequest {
    /// Require fresh request identity and no unresolved/missing/quarantined
    /// candidate. The actual terminal journal status is checked under lock.
    pub fn new(key: RequestKey, prior: &RecoveryReview) -> Result<Self, RecoveryError> {
        if key.session_id.is_nil()
            || key.request_id.is_nil()
            || key.request_id == prior.request.key.request_id
            || !eligible_review(prior)
        {
            return Err(RecoveryError::InvalidRequest);
        }
        let mut authorization = prior.request.clone();
        authorization.key = key;
        Ok(Self {
            authorization,
            prior: prior.clone(),
        })
    }

    /// Exact new dual-scope request.
    pub fn authorization(&self) -> &RecoveryRequest {
        &self.authorization
    }
    /// Previous read-only review, not consent to close an operation.
    pub fn prior(&self) -> &RecoveryReview {
        &self.prior
    }
}

/// A distinct trusted confirmation of retention-only closure.
pub trait RetentionAccessBackend: RecoveryAccessBackend {
    /// Explicitly confirm the exact accounted history and current review.
    /// The seal prevents future recovery admission and releases no quota.
    fn confirm_retention(
        &mut self,
        request: &RetentionRequest,
        current: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreDigest {
    source_index: usize,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealRecord {
    version: u32,
    operation_id: Uuid,
    move_sha256: String,
    restore_digests: Vec<RestoreDigest>,
    item_count: usize,
    prior_review_request_id: Uuid,
    session_id: Uuid,
    request_id: Uuid,
}

fn terminal_digests(
    historical: &JournalReport,
    attempts: &[&super::RestoreHistory],
) -> Result<Vec<RestoreDigest>, RecoveryError> {
    if !historical.reopened
        || !matches!(
            historical.status(),
            JournalStatus::Completed | JournalStatus::Stopped
        )
    {
        return Err(RecoveryError::InvalidRequest);
    }
    let moved: Vec<_> = historical
        .entries()
        .filter_map(|(index, _, _, state)| (state == JournalItemState::Moved).then_some(index))
        .collect();
    if moved.len() != attempts.len()
        || attempts
            .iter()
            .any(|h| h.state != RestoreState::Restored || !moved.contains(&h.source_index))
        || moved
            .iter()
            .any(|index| !attempts.iter().any(|h| h.source_index == *index))
    {
        return Err(RecoveryError::InvalidRequest);
    }
    Ok(attempts
        .iter()
        .map(|h| RestoreDigest {
            source_index: h.source_index,
            sha256: h.sha256.clone(),
        })
        .collect())
}

impl SealRecord {
    fn validate(
        &self,
        historical: &JournalReport,
        history: &LockedRestoreHistory,
    ) -> Result<(), RecoveryError> {
        let attempts: Vec<_> = history
            .history
            .iter()
            .chain(&history.continuations)
            .collect();
        self.validate_evidence(historical, &attempts)
    }

    fn validate_evidence(
        &self,
        historical: &JournalReport,
        attempts: &[&super::RestoreHistory],
    ) -> Result<(), RecoveryError> {
        let used = |id: Uuid| {
            id == historical.manifest.request_id
                || attempts
                    .iter()
                    .any(|h| id == h.request_id || id == h.review_request_id)
        };
        if self.version != 1
            || self.operation_id != historical.operation_id()
            || historical.historical_sha256.as_deref() != Some(self.move_sha256.as_str())
            || self.restore_digests != terminal_digests(historical, attempts)?
            || self.item_count != historical.manifest.items.len()
            || self.session_id.is_nil()
            || self.request_id.is_nil()
            || self.prior_review_request_id.is_nil()
            || self.request_id == self.prior_review_request_id
            || used(self.request_id)
            || used(self.prior_review_request_id)
        {
            return Err(JournalError::InvalidLog.into());
        }
        Ok(())
    }

    fn from_request(
        request: &RetentionRequest,
        historical: &JournalReport,
        history: &LockedRestoreHistory,
    ) -> Result<Self, RecoveryError> {
        let record = Self {
            version: 1,
            operation_id: historical.operation_id(),
            move_sha256: request.authorization.journal_sha256.clone(),
            restore_digests: terminal_digests(
                historical,
                &history
                    .history
                    .iter()
                    .chain(&history.continuations)
                    .collect::<Vec<_>>(),
            )?,
            item_count: historical.manifest.items.len(),
            prior_review_request_id: request.prior.request.key.request_id,
            session_id: request.authorization.key.session_id,
            request_id: request.authorization.key.request_id,
        };
        record.validate(historical, history)?;
        Ok(record)
    }
}

fn no_observations(locked: &FileSink, historical: &JournalReport) -> Result<(), RecoveryError> {
    let id = historical.operation_id();
    if sidecar_present(locked, &super::reconciliation::filename(id))? {
        return Err(JournalError::InvalidLog.into());
    }
    for sequence in 1..=super::MAX_CONTINUATION_ATTEMPTS {
        if sidecar_present(
            locked,
            &super::reconciliation::continuation_filename(id, sequence),
        )? {
            return Err(JournalError::InvalidLog.into());
        }
    }
    Ok(())
}

fn same_store(locked: &FileSink) -> Result<super::super::AbsoluteChain, RecoveryError> {
    let store = private_store(&locked.store.path)?;
    if store.root().identity != locked.store.root().identity {
        return Err(JournalError::InvalidStore.into());
    }
    Ok(store)
}

fn decode(bytes: &[u8]) -> Result<SealRecord, RecoveryError> {
    if bytes.len() <= 66
        || bytes.len() > MAX_RETENTION_BYTES
        || bytes[64] != b' '
        || !bytes.ends_with(b"\n")
        || bytes[..bytes.len() - 1].contains(&b'\n')
    {
        return Err(JournalError::InvalidLog.into());
    }
    let record: SealRecord = serde_json::from_slice(&bytes[65..bytes.len() - 1])
        .map_err(|_| JournalError::InvalidLog)?;
    if frame(&record)?.0 != bytes {
        return Err(JournalError::InvalidLog.into());
    }
    Ok(record)
}

/// Immutable retention-only closure of a completely accounted history.
/// Still occupies its original operation reservation. Not a deletion permit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableRetentionSeal(SealRecord);

impl DurableRetentionSeal {
    /// Sealed operation.
    pub fn operation_id(&self) -> Uuid {
        self.0.operation_id
    }
    /// Original move log digest.
    pub fn move_sha256(&self) -> &str {
        &self.0.move_sha256
    }
    /// Restore log digests in exact V1/V2 order.
    pub fn restore_digests(&self) -> impl Iterator<Item = (usize, &str)> {
        self.0
            .restore_digests
            .iter()
            .map(|d| (d.source_index, d.sha256.as_str()))
    }
    /// Number of accounted historical candidates.
    pub fn item_count(&self) -> usize {
        self.0.item_count
    }
    /// Independent confirmation identity.
    pub fn request_key(&self) -> RequestKey {
        RequestKey {
            session_id: self.0.session_id,
            request_id: self.0.request_id,
        }
    }

    /// Read and validate the exact seal against all retained history bytes.
    /// Never repair a missing or altered log, or open the source roots.
    pub fn inspect_existing(store: &Path, operation_id: Uuid) -> Result<Self, RecoveryError> {
        if operation_id.is_nil() {
            return Err(RecoveryError::InvalidRequest);
        }
        let locked = open_file_sink(private_store(store)?, move_filename(operation_id))?;
        let historical = locked.read_retained_report(operation_id)?;
        let history = LockedRestoreHistory::open_inner(&locked, &historical, true)?;
        LockedRestoreHistory::check_handle_budget(
            &locked,
            history.continuations.len() + usize::from(history.history.is_some()) + 1,
        )?;
        no_observations(&locked, &historical)?;
        let seal = open_file_sink(same_store(&locked)?, filename(operation_id))?;
        if seal
            .file
            .metadata()
            .map_err(|_| JournalError::InvalidLog)?
            .len()
            > MAX_RETENTION_BYTES as u64
        {
            return Err(JournalError::InvalidLog.into());
        }
        let bytes = seal.read_bytes()?;
        let record = decode(&bytes)?;
        record.validate(&historical, &history)?;
        if locked.read_retained_report(operation_id)?.historical_sha256
            != historical.historical_sha256
            || seal.read_bytes()? != bytes
        {
            return Err(RecoveryError::JournalChanged);
        }
        history.revalidate_inner(&locked, &historical, None, true)?;
        no_observations(&locked, &historical)?;
        Ok(Self(record))
    }
}

impl CleanupSession {
    /// Obtain a fresh, distinct dual-scope confirmation and create a bounded
    /// retention seal after releasing both scopes. No history is deleted or
    /// archived; existing operation IDs cannot be reused while a seal remains.
    pub fn seal_retention<B: RetentionAccessBackend>(
        &mut self,
        store: &Path,
        request: &RetentionRequest,
        backend: &mut B,
        cancellation: &CancellationToken,
    ) -> Result<DurableRetentionSeal, RecoveryError> {
        self.admit_request(request.authorization.key)?;
        let result = probe_with(
            store,
            &request.authorization,
            backend,
            cancellation,
            |locked, historical, history| {
                SealRecord::from_request(request, historical, history)?;
                no_observations(locked, historical)?;
                LockedRestoreHistory::check_handle_budget(
                    locked,
                    history.continuations.len() + usize::from(history.history.is_some()) + 1,
                )?;
                Ok(())
            },
            |backend, current| {
                if !eligible_review(current)
                    || current.entries != request.prior.entries
                    || current.restore_history != request.prior.restore_history
                    || current.continuations != request.prior.continuations
                {
                    return Err(RecoveryError::ObservationChanged);
                }
                Ok(backend.confirm_retention(request, current)?)
            },
            |locked, historical, history, _| {
                let record = SealRecord::from_request(request, historical, history)?;
                history.revalidate(locked, historical)?;
                no_observations(locked, historical)?;
                let (bytes, _) = frame(&record)?;
                if bytes.len() > MAX_RETENTION_BYTES {
                    return Err(JournalError::Budget.into());
                }
                super::check_cancel(cancellation)?;
                let mut sink = create_file_sink(
                    same_store(locked)?,
                    filename(record.operation_id),
                    cancellation,
                )?;
                sink.append(&bytes)?;
                let verify = || -> Result<(), RecoveryError> {
                    if locked
                        .read_retained_report(record.operation_id)?
                        .historical_sha256
                        != historical.historical_sha256
                        || sink.read_bytes()? != bytes
                    {
                        return Err(RecoveryError::JournalChanged);
                    }
                    history.revalidate_inner(locked, historical, None, true)?;
                    no_observations(locked, historical)?;
                    Ok(())
                };
                verify().map_err(|_| JournalError::PersistenceUncertain)?;
                Ok(DurableRetentionSeal(record))
            },
        );
        if matches!(
            result,
            Err(RecoveryError::Access(
                CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
            ))
        ) {
            self.close();
        }
        result
    }
}

#[path = "filesystem_archive.rs"]
mod archive;
pub use archive::{DurableArchiveIndex, DurableJournalArchive};
