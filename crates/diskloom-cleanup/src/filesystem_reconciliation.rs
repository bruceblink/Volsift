//! Separately confirmed observation receipts for uncertain V1 and V2 restores.
//! Historical move/restore logs remain immutable. A receipt never resolves
//! the historical result, grants authority, or makes another attempt eligible.

use super::super::{MAX_OBSERVATION_BYTES, Sink, create_file_sink, frame};
use super::{
    CancellationToken, CleanupAccessError, CleanupSession, FileSink, FinalDecision, JournalError,
    JournalReport, LockedRestoreHistory, MAX_CONTINUATION_ATTEMPTS, RecoveryAccessBackend,
    RecoveryCoordination, RecoveryDisposition, RecoveryError, RecoveryLocation, RecoveryRequest,
    RecoveryReview, RequestKey, RestoreState, digest, open_file_sink, open_historical,
    private_store, probe_with, restore,
};
use rustix::fs::{self, AtFlags};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

pub(super) fn filename(operation_id: Uuid) -> String {
    format!("{operation_id}.reconcile-v1")
}

pub(super) fn continuation_filename(operation_id: Uuid, sequence: u8) -> String {
    format!("{operation_id}.reconcile-next-v2-{sequence:02}")
}

fn receipt_filename(operation_id: Uuid, sequence: Option<u8>) -> String {
    match sequence {
        None => filename(operation_id),
        Some(sequence) => continuation_filename(operation_id, sequence),
    }
}

/// Only a current location observation; neither proves a restore succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UncertainRestoreObservation {
    /// Original location matches; exact quarantine leaf is absent.
    AtSource,
    /// Original location matches; quarantine ancestor is missing.
    AtSourceWithMissingQuarantineAncestor,
    /// Quarantine location matches; original leaf is absent.
    InQuarantine,
}

/// Fresh request bound to a previous, conflict-free uncertain restore review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciliationRequest {
    authorization: RecoveryRequest,
    prior: RecoveryReview,
    observation: UncertainRestoreObservation,
    sequence: Option<u8>,
}

impl ReconciliationRequest {
    /// Require a new request ID and an uncertain, plausible V1 observation.
    /// The original V1 constructor never selects a continuation.
    pub fn new(key: RequestKey, prior: &RecoveryReview) -> Result<Self, RecoveryError> {
        Self::for_sequence(key, prior, None)
    }

    /// Independently review the exact final, uncertain V2 attempt.
    /// A successful or interrupted-before-intent attempt is not eligible.
    /// This can never authorize another restore or resolve the recorded state.
    pub fn continuation(
        key: RequestKey,
        prior: &RecoveryReview,
        sequence: u8,
    ) -> Result<Self, RecoveryError> {
        Self::for_sequence(key, prior, Some(sequence))
    }

    fn for_sequence(
        key: RequestKey,
        prior: &RecoveryReview,
        sequence: Option<u8>,
    ) -> Result<Self, RecoveryError> {
        if key.session_id.is_nil()
            || key.request_id.is_nil()
            || key.request_id == prior.request.key.request_id
            || prior.coordination() != RecoveryCoordination::NeedsReconciliation
        {
            return Err(RecoveryError::InvalidRequest);
        }
        let history = match sequence {
            None if prior.continuations.is_empty() => prior.restore_history(),
            Some(sequence)
                if usize::from(sequence) == prior.continuations.len()
                    && (1..=MAX_CONTINUATION_ATTEMPTS).contains(&sequence) =>
            {
                prior.continuations.last()
            }
            _ => None,
        }
        .filter(|history| history.state() == RestoreState::Uncertain)
        .ok_or(RecoveryError::InvalidRequest)?;
        let entry = prior
            .entries()
            .iter()
            .find(|e| e.source_index == history.source_index())
            .ok_or(RecoveryError::InvalidRequest)?;
        if entry.disposition != RecoveryDisposition::RestoreUncertain {
            return Err(RecoveryError::InvalidRequest);
        }
        let observation = match (entry.source_location, entry.quarantine_location) {
            (RecoveryLocation::MatchesRecordedDirectory, RecoveryLocation::Absent) => {
                UncertainRestoreObservation::AtSource
            }
            (RecoveryLocation::MatchesRecordedDirectory, RecoveryLocation::MissingAncestor) => {
                UncertainRestoreObservation::AtSourceWithMissingQuarantineAncestor
            }
            (RecoveryLocation::Absent, RecoveryLocation::MatchesRecordedDirectory) => {
                UncertainRestoreObservation::InQuarantine
            }
            _ => return Err(RecoveryError::InvalidRequest),
        };
        let mut authorization = prior.request.clone();
        authorization.key = key;
        Ok(Self {
            authorization,
            prior: prior.clone(),
            observation,
            sequence,
        })
    }

    /// The exact V2 sequence, or None for the legacy V1 observation.
    pub fn continuation_sequence(&self) -> Option<u8> {
        self.sequence
    }

    /// Exact new request for two independent selections.
    pub fn authorization(&self) -> &RecoveryRequest {
        &self.authorization
    }
    /// Previous review, not an approval for this request.
    pub fn prior(&self) -> &RecoveryReview {
        &self.prior
    }
    /// Current location expected to be re-observed.
    pub fn observation(&self) -> UncertainRestoreObservation {
        self.observation
    }

    fn record(&self) -> ReceiptRecord {
        let history = match self.sequence {
            Some(_) => self.prior.continuations.last(),
            None => self.prior.restore_history(),
        }
        .expect("validated uncertain review");
        ReceiptRecord {
            version: if self.sequence.is_some() { 2 } else { 1 },
            operation_id: self.authorization.operation_id,
            journal_sha256: self.authorization.journal_sha256.clone(),
            restore_sha256: history.sha256().to_owned(),
            source_index: history.source_index(),
            prior_review_request_id: self.prior.request.key.request_id,
            session_id: self.authorization.key.session_id,
            request_id: self.authorization.key.request_id,
            observation: self.observation,
            continuation_sequence: self.sequence,
        }
    }
}

/// A separate trusted local confirmation of the exact observation receipt.
/// This is distinct from ordinary recovery review and restore confirmation.
pub trait ReconciliationAccessBackend: RecoveryAccessBackend {
    /// Present the exact prior/new review and location; approval only records
    /// evidence of an uncertain attempt. Both newly selected leases are live.
    fn confirm_reconciliation(
        &mut self,
        request: &ReconciliationRequest,
        current: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptRecord {
    version: u32,
    operation_id: Uuid,
    journal_sha256: String,
    restore_sha256: String,
    source_index: usize,
    prior_review_request_id: Uuid,
    session_id: Uuid,
    request_id: Uuid,
    observation: UncertainRestoreObservation,
    // Omit this field entirely for V1: canonical historical bytes unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    continuation_sequence: Option<u8>,
}

impl ReceiptRecord {
    fn validate(
        &self,
        historical: &JournalReport,
        history: &LockedRestoreHistory,
    ) -> Result<(), RecoveryError> {
        let (known, side) = match self.continuation_sequence {
            None if history.continuations.is_empty() => {
                let file = history.file.as_ref().ok_or(RecoveryError::InvalidRequest)?;
                let known = history
                    .history
                    .as_ref()
                    .ok_or(RecoveryError::InvalidRequest)?;
                let bytes = file.read_bytes()?;
                if digest(&bytes) != known.sha256() {
                    return Err(RecoveryError::RestoreJournalChanged);
                }
                (known, restore::read_restore(&bytes, historical)?)
            }
            Some(sequence)
                if (1..=MAX_CONTINUATION_ATTEMPTS).contains(&sequence)
                    && usize::from(sequence) == history.continuations.len() =>
            {
                let known = history
                    .continuations
                    .last()
                    .ok_or(RecoveryError::InvalidRequest)?;
                (known, history.read_continuation(historical, sequence)?)
            }
            _ => return Err(JournalError::InvalidLog.into()),
        };
        // The validated preceding V2 chain binds every previous receipt;
        // none of those request/review identities may be reused.
        let reused = |id: Uuid| {
            id == historical.manifest.request_id
                || history
                    .history
                    .iter()
                    .chain(&history.continuations)
                    .any(|h| id == h.request_id || id == h.review_request_id)
        };
        let version = if self.continuation_sequence.is_some() {
            2
        } else {
            1
        };
        if self.version != version
            || self.operation_id != historical.operation_id()
            || !historical.reopened
            || historical.historical_sha256.as_deref() != Some(self.journal_sha256.as_str())
            || known.sha256() != self.restore_sha256
            || known.state() != RestoreState::Uncertain
            || side.state() != RestoreState::Uncertain
            || side.continuation_sequence() != self.continuation_sequence
            || side.source_index() != self.source_index
            || self.session_id.is_nil()
            || self.request_id.is_nil()
            || self.prior_review_request_id.is_nil()
            || self.request_id == self.prior_review_request_id
            || reused(self.request_id)
            || reused(self.prior_review_request_id)
        {
            return Err(JournalError::InvalidLog.into());
        }
        Ok(())
    }
}

fn decode(
    bytes: &[u8],
    historical: &JournalReport,
    history: &LockedRestoreHistory,
) -> Result<ReceiptRecord, RecoveryError> {
    if bytes.len() <= 66
        || bytes.len() > MAX_OBSERVATION_BYTES
        || bytes[64] != b' '
        || !bytes.ends_with(b"\n")
        || bytes[..bytes.len() - 1].contains(&b'\n')
    {
        return Err(JournalError::InvalidLog.into());
    }
    let payload = &bytes[65..bytes.len() - 1];
    let record: ReceiptRecord =
        serde_json::from_slice(payload).map_err(|_| JournalError::InvalidLog)?;
    if frame(&record)?.0 != bytes {
        return Err(JournalError::InvalidLog.into());
    }
    record.validate(historical, history)?;
    Ok(record)
}

fn absent(locked: &FileSink, name: &str) -> Result<(), RecoveryError> {
    locked.check_live()?;
    match fs::statat(&locked.store.root().file, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(rustix::io::Errno::NOENT) => Ok(()),
        _ => Err(JournalError::Unavailable.into()),
    }
}

fn same_store(
    locked: &FileSink,
) -> Result<super::super::super::super::AbsoluteChain, RecoveryError> {
    let store = private_store(&locked.store.path)?;
    if store.root().identity != locked.store.root().identity {
        return Err(JournalError::InvalidStore.into());
    }
    Ok(store)
}

/// Immutable private-store observation evidence. Not a current observation,
/// authority, a successful restore outcome, or an executable retry decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurableReconciliationReceipt(ReceiptRecord);

impl DurableReconciliationReceipt {
    /// Operation bound to the original move and restore log digests.
    pub fn operation_id(&self) -> Uuid {
        self.0.operation_id
    }
    /// Exact V2 restore sequence, or None for the V1 observation format.
    pub fn continuation_sequence(&self) -> Option<u8> {
        self.0.continuation_sequence
    }
    /// Original report index observed.
    pub fn source_index(&self) -> usize {
        self.0.source_index
    }
    /// Newly confirmed location at receipt creation, not a live assertion.
    pub fn observation(&self) -> UncertainRestoreObservation {
        self.0.observation
    }
    /// Fresh request identifier.
    pub fn request_key(&self) -> RequestKey {
        RequestKey {
            session_id: self.0.session_id,
            request_id: self.0.request_id,
        }
    }
    /// Exact historical restore bytes digest.
    pub fn restore_sha256(&self) -> &str {
        &self.0.restore_sha256
    }
    /// Exact historical move bytes digest.
    pub fn journal_sha256(&self) -> &str {
        &self.0.journal_sha256
    }

    /// Read one existing receipt, locking move, restore then receipt in that
    /// order. Refuse corrupt, truncated, aliased or unbound receipts.
    pub fn inspect_existing(store: &Path, operation_id: Uuid) -> Result<Self, RecoveryError> {
        Self::inspect(store, operation_id, None)
    }

    /// Inspect the observation of the specified final uncertain V2 attempt.
    /// Lock the whole restore prefix before the observation receipt.
    pub fn inspect_continuation(
        store: &Path,
        operation_id: Uuid,
        sequence: u8,
    ) -> Result<Self, RecoveryError> {
        if !(1..=MAX_CONTINUATION_ATTEMPTS).contains(&sequence) {
            return Err(RecoveryError::InvalidRequest);
        }
        Self::inspect(store, operation_id, Some(sequence))
    }

    fn inspect(
        store: &Path,
        operation_id: Uuid,
        sequence: Option<u8>,
    ) -> Result<Self, RecoveryError> {
        let locked = open_historical(operation_id, store)?;
        let historical = locked.read_report(operation_id)?;
        let history = LockedRestoreHistory::open(&locked, &historical)?;
        LockedRestoreHistory::check_handle_budget(
            &locked,
            history.continuations.len() + usize::from(history.history.is_some()) + 1,
        )?;
        let file = open_file_sink(
            same_store(&locked)?,
            receipt_filename(operation_id, sequence),
        )?;
        if file
            .file
            .metadata()
            .map_err(|_| JournalError::InvalidLog)?
            .len()
            > MAX_OBSERVATION_BYTES as u64
        {
            return Err(JournalError::InvalidLog.into());
        }
        let bytes = file.read_bytes()?;
        let receipt = decode(&bytes, &historical, &history)?;
        if receipt.continuation_sequence != sequence {
            return Err(JournalError::InvalidLog.into());
        }
        if locked.read_report(operation_id)?.historical_sha256 != historical.historical_sha256
            || file.read_bytes()? != bytes
        {
            return Err(RecoveryError::JournalChanged);
        }
        history.revalidate(&locked, &historical)?;
        Ok(Self(receipt))
    }
}

impl CleanupSession {
    /// Re-select both roots and obtain distinct consent before creating one
    /// bounded, create-new receipt. No source/quarantine mutation. Any file
    /// at the receipt name (including incomplete data) blocks another try.
    pub fn reconcile_uncertain_restore<B: ReconciliationAccessBackend>(
        &mut self,
        store: &Path,
        request: &ReconciliationRequest,
        backend: &mut B,
        cancellation: &CancellationToken,
    ) -> Result<DurableReconciliationReceipt, RecoveryError> {
        self.admit_request(request.authorization.key)?;
        let record = request.record();
        let name = receipt_filename(record.operation_id, record.continuation_sequence);
        let result = probe_with(
            store,
            &request.authorization,
            backend,
            cancellation,
            |locked, historical, history| {
                record.validate(historical, history)?;
                LockedRestoreHistory::check_handle_budget(
                    locked,
                    history.continuations.len() + usize::from(history.history.is_some()) + 1,
                )?;
                absent(locked, &name)
            },
            |backend, current| {
                if current.entries != request.prior.entries
                    || current.restore_history != request.prior.restore_history
                    || current.continuations != request.prior.continuations
                {
                    return Err(RecoveryError::ObservationChanged);
                }
                Ok(backend.confirm_reconciliation(request, current)?)
            },
            |locked, historical, history, _| {
                record.validate(historical, history)?;
                history.revalidate(locked, historical)?;
                absent(locked, &name)?;
                let (bytes, _) = frame(&record)?;
                if bytes.len() > MAX_OBSERVATION_BYTES {
                    return Err(JournalError::Budget.into());
                }
                super::check_cancel(cancellation)?;
                let mut sink = create_file_sink(same_store(locked)?, name.clone(), cancellation)?;
                sink.append(&bytes)?;
                let verify = || -> Result<(), RecoveryError> {
                    if locked.read_report(record.operation_id)?.historical_sha256
                        != historical.historical_sha256
                        || sink.read_bytes()? != bytes
                    {
                        return Err(JournalError::PersistenceUncertain.into());
                    }
                    history.revalidate(locked, historical)?;
                    Ok(())
                };
                verify().map_err(|_| JournalError::PersistenceUncertain)?;
                Ok(DurableReconciliationReceipt(record.clone()))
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
