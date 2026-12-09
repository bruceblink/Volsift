//! P4-B2 direct-distribution quarantine execution, using ordinary OS access.
//! Trusted local UI interaction is mandatory. No sandbox or IPC write grant,
//! arbitrary paths, overwrite, delete, automatic retry or rollback.

use super::super::super::{
    CandidateStamp, FilesystemError, PinnedDir, RelativeChain, require_absent, verify_disjoint,
};
use super::super::{
    Budget, Candidate, Identities, PlanLimits, PlanPreflightError, PreparedCleanupPlan, inventory,
    rule_evidence,
};
use super::{
    ConfiguredJournalStore, DurableCleanupJournal, JournalError, JournalReport,
    MAX_CONTINUATION_ATTEMPTS, MoveOutcome, recovery,
};
use crate::{
    CancellationToken,
    access::{
        CleanupAccessError, CleanupRequest, CleanupSession, FinalDecision, ScopeEvidence,
        ScopeRole, WriteScopeBackend, check_context, check_pair, check_scope,
    },
};
use rustix::{
    fs::{self, Mode, RenameFlags},
    process::geteuid,
};
use sha2::{Digest, Sha256};
use std::{ffi::OsStr, os::unix::fs::MetadataExt};
use uuid::Uuid;

/// Process-local guard for an actual directory picked in the ordinary
/// desktop mode. A trusted UI must construct it from its native picker
/// response; this guard adds no OS permission and is not a bookmark.
pub struct LocalDirectorySelection {
    chain: super::super::super::AbsoluteChain,
    key: crate::access::RequestKey,
    role: ScopeRole,
}

impl LocalDirectorySelection {
    /// Pin every component of the actual selected directory, without links.
    pub fn observe(
        key: crate::access::RequestKey,
        role: ScopeRole,
        path: &std::path::Path,
    ) -> Result<Self, CleanupAccessError> {
        let chain = super::super::super::AbsoluteChain::open(path)
            .map_err(|_| CleanupAccessError::ScopeDenied)?;
        let selection = Self { chain, key, role };
        selection.evidence()?;
        Ok(selection)
    }

    /// Recheck the exact pinned identity, not a cached path observation.
    pub fn evidence(&self) -> Result<ScopeEvidence, CleanupAccessError> {
        self.chain
            .revalidate()
            .map_err(|_| CleanupAccessError::IdentityChanged)?;
        let identity = &self.chain.root().identity;
        Ok(ScopeEvidence {
            key: self.key,
            role: self.role,
            path: self.chain.path.clone(),
            device: identity.device,
            inode: identity.inode,
        })
    }
}

/// Limit direct operations to the existing V1 + V2 restore history capacity.
/// Larger reviewed selections must be split and independently confirmed.
pub const MAX_DIRECT_CLEANUP_ITEMS: usize = MAX_CONTINUATION_ATTEMPTS as usize + 1;

/// Failure of a locally confirmed direct-distribution operation. If an
/// operation journal exists, inspect it independently before any new action.
#[derive(Debug, thiserror::Error)]
pub enum DirectExecutionError {
    /// Trusted context, selection, consent or cancellation failed.
    #[error(transparent)]
    Access(#[from] CleanupAccessError),
    /// The current bounded plan no longer matches the review.
    #[error(transparent)]
    Preflight(#[from] PlanPreflightError),
    /// Durable state could not be created or recorded.
    #[error(transparent)]
    Journal(#[from] JournalError),
    /// Handle-relative filesystem boundary check failed.
    #[error(transparent)]
    Filesystem(#[from] FilesystemError),
    /// The operating system refused a directory creation or rename.
    #[error("quarantine operation failed: {0}")]
    Syscall(rustix::io::Errno),
    /// The candidate or its durable result could not be established.
    #[error("quarantine outcome uncertain; inspect the durable journal")]
    OutcomeUncertain,
}

fn active<B: WriteScopeBackend>(
    request: &CleanupRequest,
    backend: &mut B,
    cancel: &CancellationToken,
    source: (&B::Lease, &ScopeEvidence),
    destination: (&B::Lease, &ScopeEvidence),
) -> Result<(), DirectExecutionError> {
    check_context(request, backend, cancel)?;
    if backend.inspect_active(source.0)? != *source.1
        || backend.inspect_active(destination.0)? != *destination.1
    {
        return Err(CleanupAccessError::IdentityChanged.into());
    }
    check_context(request, backend, cancel)?;
    Ok(())
}

impl DurableCleanupJournal {
    fn verify_direct_writer(&self) -> Result<(), JournalError> {
        recovery::ensure_unsealed(&self.0.sink)?;
        let bytes = self.0.sink.read_bytes()?;
        if Sha256::digest(&bytes) != self.0.expected_bytes.clone().finalize() {
            return Err(JournalError::PersistenceUncertain);
        }
        Ok(())
    }

    fn direct_stop(&mut self) -> Result<(), JournalError> {
        self.verify_direct_writer()?;
        self.stop()?;
        self.verify_direct_writer()
    }

    fn direct_result(&mut self, index: usize, result: MoveOutcome) -> Result<(), JournalError> {
        self.verify_direct_writer()?;
        self.record_move_result(index, result)?;
        self.verify_direct_writer()
    }
}

fn private_child(parent: &PinnedDir, name: &OsStr) -> Result<PinnedDir, DirectExecutionError> {
    // Never reuse a directory, even if it already has the expected mode.
    fs::mkdirat(&parent.file, name, Mode::RWXU).map_err(DirectExecutionError::Syscall)?;
    let dir = parent.open_child(name)?;
    check_private_child(parent, &dir, name)?;
    dir.file
        .sync_all()
        .and_then(|_| parent.file.sync_all())
        .map_err(|_| JournalError::PersistenceUncertain)?;
    check_private_child(parent, &dir, name)?;
    Ok(dir)
}

fn check_private_child(
    parent: &PinnedDir,
    pinned: &PinnedDir,
    name: &OsStr,
) -> Result<(), DirectExecutionError> {
    let current = parent.open_child(name)?;
    let m = current.file.metadata().map_err(FilesystemError::Metadata)?;
    if current.identity != pinned.identity
        || !current.identity.same_mount(&parent.identity)
        || m.uid() != geteuid().as_raw()
        || m.mode() & 0o7777 != 0o700
    {
        return Err(FilesystemError::IdentityChanged.into());
    }
    Ok(())
}

// Validate the exact originally prepared item both before and after moving.
// The rename may change the directory's ctime; descendant metadata must match.
fn check_position(
    prepared: &PreparedCleanupPlan,
    position: usize,
    destination: &RelativeChain,
    moved: bool,
    cancel: &CancellationToken,
) -> Result<(), DirectExecutionError> {
    let entry = &prepared.plan.entries()[position];
    let finding = entry.finding();
    let candidate: &Candidate = &prepared.candidates[position];
    let name = finding
        .path
        .file_name()
        .ok_or(FilesystemError::InvalidPath)?;
    prepared.source.revalidate()?;
    prepared.quarantine.revalidate()?;
    verify_disjoint(&prepared.source, &prepared.quarantine)?;
    candidate.parent.revalidate(prepared.source.root())?;
    destination.revalidate(prepared.quarantine.root())?;
    let src = candidate.parent.last(prepared.source.root());
    let dst = destination.last(prepared.quarantine.root());
    let current = if moved {
        require_absent(src, name)?;
        dst.open_child(name)?
    } else {
        require_absent(dst, name)?;
        src.open_child(name)?
    };
    let stamp = CandidateStamp::read(&current.file)?;
    if current.identity != candidate.leaf.identity
        || (!moved && stamp != candidate.stamp)
        || (moved
            && (stamp.mode, stamp.modified, stamp.bytes)
                != (
                    candidate.stamp.mode,
                    candidate.stamp.modified,
                    candidate.stamp.bytes,
                ))
        || rule_evidence(src, finding, &prepared.source.root().identity, cancel)?
            != candidate.markers
    {
        return Err(PlanPreflightError::ObservationChanged.into());
    }
    let mut budget = Budget::new(prepared.limits);
    let mut identities = Identities::protect_roots(&prepared.source, &prepared.quarantine);
    if inventory(
        &current,
        finding,
        entry.source_index(),
        &prepared.source.root().identity,
        &mut budget,
        &mut identities,
        cancel,
    )? != candidate.inventory
        || CandidateStamp::read(&current.file)? != stamp
    {
        return Err(PlanPreflightError::ObservationChanged.into());
    }
    candidate.parent.revalidate(prepared.source.root())?;
    destination.revalidate(prepared.quarantine.root())?;
    let final_leaf = if moved {
        require_absent(src, name)?;
        dst.open_child(name)?
    } else {
        require_absent(dst, name)?;
        src.open_child(name)?
    };
    if final_leaf.identity != current.identity
        || CandidateStamp::read(&final_leaf.file)? != stamp
        || rule_evidence(src, finding, &prepared.source.root().identity, cancel)?
            != candidate.markers
    {
        return Err(PlanPreflightError::ObservationChanged.into());
    }
    prepared.source.revalidate()?;
    prepared.quarantine.revalidate()?;
    if cancel.is_cancelled() {
        return Err(CleanupAccessError::Cancelled.into());
    }
    Ok(())
}

impl CleanupSession {
    /// Execute the exact reviewed quarantine plan with a trusted local
    /// selection/confirmation backend. Both selection leases remain alive
    /// throughout preparation, final consent, every syscall and receipt.
    /// No move occurs before durable intent. Cancellation stops later items;
    /// once a rename was attempted, bounded outcome observation is completed
    /// even if cancellation is requested. No retry or rollback is performed.
    /// The caller supplies a pre-generated operation UUID for later inspection.
    pub fn execute_quarantine<B: WriteScopeBackend>(
        &mut self,
        config: &ConfiguredJournalStore,
        operation_id: Uuid,
        request: &CleanupRequest,
        backend: &mut B,
        cancel: &CancellationToken,
    ) -> Result<JournalReport, DirectExecutionError> {
        self.admit_request(request.key())?;
        let result = execute(config, operation_id, request, backend, cancel);
        if matches!(
            result,
            Err(DirectExecutionError::Access(
                CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
            ))
        ) {
            self.close();
        }
        result
    }
}

fn execute<B: WriteScopeBackend>(
    config: &ConfiguredJournalStore,
    operation_id: Uuid,
    request: &CleanupRequest,
    backend: &mut B,
    cancel: &CancellationToken,
) -> Result<JournalReport, DirectExecutionError> {
    if operation_id.is_nil() || request.plan().entries().len() > MAX_DIRECT_CLEANUP_ITEMS {
        return Err(CleanupAccessError::InvalidRequest.into());
    }
    config.check_unindexed(operation_id)?;
    check_context(request, backend, cancel)?;
    let selected_source = backend.select(request, ScopeRole::Source)?;
    let source = backend.inspect_selection(&selected_source)?;
    check_scope(request, ScopeRole::Source, &source)?;
    check_context(request, backend, cancel)?;
    let selected_destination = backend.select(request, ScopeRole::Destination)?;
    let destination = backend.inspect_selection(&selected_destination)?;
    check_scope(request, ScopeRole::Destination, &destination)?;
    check_pair(&source, &destination)?;
    check_context(request, backend, cancel)?;
    let left = backend.acquire(selected_source)?;
    check_context(request, backend, cancel)?;
    let right = backend.acquire(selected_destination)?;
    let live = |backend: &mut B| {
        active(
            request,
            backend,
            cancel,
            (&left, &source),
            (&right, &destination),
        )
    };
    live(backend)?;
    // Leave capacity for transient operation and item parent handles.
    let limits = PlanLimits {
        pinned_dirs: PlanLimits::default().pinned_dirs - 4,
        ..PlanLimits::default()
    };
    let prepared =
        PreparedCleanupPlan::inspect(request.plan().clone(), &destination.path, limits, cancel)?;
    if super::object_key(&prepared.source.root().identity) != (source.device, source.inode)
        || super::object_key(&prepared.quarantine.root().identity)
            != (destination.device, destination.inode)
    {
        return Err(CleanupAccessError::IdentityChanged.into());
    }
    config.check_plan(&prepared)?;
    live(backend)?;
    if backend.final_confirmation(request, &source, &destination)? != FinalDecision::Approve {
        return Err(CleanupAccessError::Cancelled.into());
    }
    live(backend)?;
    prepared.revalidate(cancel)?;
    let mut journal =
        DurableCleanupJournal::create(config, operation_id, request, &prepared, cancel)?;
    journal.verify_direct_writer()?;
    let op_name = operation_id.to_string();
    // Empty operation directories are not reclaimed automatically on failure.
    let operation = match (|| {
        live(backend)?;
        config.check_unindexed(operation_id)?;
        prepared.quarantine.revalidate()?;
        private_child(prepared.quarantine.root(), OsStr::new(&op_name))
    })() {
        Ok(dir) => dir,
        Err(error) => {
            journal.direct_stop()?;
            return Err(error);
        }
    };
    for (position, entry) in request.plan().entries().iter().enumerate() {
        let index = entry.source_index();
        let index_name = index.to_string();
        let before = (|| {
            live(backend)?;
            config.check_unindexed(operation_id)?;
            prepared.source.revalidate()?;
            prepared.quarantine.revalidate()?;
            check_private_child(prepared.quarantine.root(), &operation, OsStr::new(&op_name))?;
            let item_dir = private_child(&operation, OsStr::new(&index_name))?;
            let chain = RelativeChain::open(
                prepared.quarantine.root(),
                vec![op_name.clone().into(), index_name.clone().into()],
            )?;
            if chain.dirs[0].identity != operation.identity
                || chain.last(prepared.quarantine.root()).identity != item_dir.identity
            {
                return Err(FilesystemError::IdentityChanged.into());
            }
            check_position(&prepared, position, &chain, false, cancel)?;
            live(backend)?;
            Ok(chain)
        })();
        let chain = match before {
            Ok(chain) => chain,
            Err(error) => {
                journal.direct_stop()?;
                return Err(error);
            }
        };
        journal.verify_direct_writer()?;
        journal.begin_move(index)?;
        journal.verify_direct_writer()?;
        let candidate = &prepared.candidates[position];
        let src = candidate.parent.last(prepared.source.root());
        let dst = chain.last(prepared.quarantine.root());
        let name = entry
            .finding()
            .path
            .file_name()
            .ok_or(FilesystemError::InvalidPath)?;
        // The last checks and rename are not an atomic source-identity
        // operation. The pinned parents and NOREPLACE guard the destination;
        // hostile concurrent source substitutions remain a documented risk.
        let attempted = (|| -> Result<(), DirectExecutionError> {
            live(backend)?;
            config.check_unindexed(operation_id)?;
            check_private_child(prepared.quarantine.root(), &operation, OsStr::new(&op_name))?;
            check_private_child(&operation, dst, OsStr::new(&index_name))?;
            check_position(&prepared, position, &chain, false, cancel)?;
            journal.verify_direct_writer()?;
            if cancel.is_cancelled() {
                return Err(CleanupAccessError::Cancelled.into());
            }
            fs::renameat_with(&src.file, name, &dst.file, name, RenameFlags::NOREPLACE)
                .map_err(DirectExecutionError::Syscall)?;
            Ok(())
        })();
        let moved = attempted.is_ok();
        // Always establish the result after entering the intent. A fresh
        // bounded observation token is not permission to move another item.
        let observation = CancellationToken::new();
        let verified = (|| -> Result<(), DirectExecutionError> {
            config.check_unindexed(operation_id)?;
            check_private_child(prepared.quarantine.root(), &operation, OsStr::new(&op_name))?;
            check_private_child(&operation, dst, OsStr::new(&index_name))?;
            check_position(&prepared, position, &chain, moved, &observation)?;
            if moved {
                for file in [
                    &candidate.leaf.file,
                    &src.file,
                    &dst.file,
                    &operation.file,
                    &prepared.quarantine.root().file,
                ] {
                    file.sync_all()
                        .map_err(|_| JournalError::PersistenceUncertain)?;
                }
                check_position(&prepared, position, &chain, true, &observation)?;
            }
            Ok(())
        })();
        if verified.is_err() {
            journal.direct_result(index, MoveOutcome::Unknown)?;
            return Err(DirectExecutionError::OutcomeUncertain);
        }
        if let Err(error) = attempted {
            journal.direct_result(index, MoveOutcome::VerifiedNotMoved)?;
            return Err(error);
        }
        journal.direct_result(index, MoveOutcome::VerifiedMoved)?;
    }
    journal.verify_direct_writer()?;
    Ok(journal.0.report)
}
