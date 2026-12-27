//! Independently confirmed restore coordination and durable outcomes.

use super::*;

/// A live, separately confirmed logging attempt. Both freshly acquired
/// leases remain owned until this value (or its in-flight successor) drops.
/// It does not expose a file-move method or a native capability.
pub struct RestoreAttempt<'a, B: RestoreAccessBackend> {
    // Release filesystem handles and both scopes before the operation lock.
    snapshot: Snapshot,
    right: B::Lease,
    left: B::Lease,
    recorder: RestoreRecorder<FileSink>,
    prior_history: LockedRestoreHistory,
    locked: FileSink,
    historical: JournalReport,
    request: RestoreRequest,
    session: &'a mut CleanupSession,
    backend: &'a mut B,
    cancellation: CancellationToken,
}

/// One durable, unresolved intent. Only a new live observation can finish
/// it; dropping this value leaves an uncertain historical record.
pub struct RestoreInFlight<'a, B: RestoreAccessBackend>(RestoreAttempt<'a, B>);

fn close_on_disconnect(session: &mut CleanupSession, error: &RestoreError) {
    if matches!(
        error,
        RestoreError::Access(
            CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
        ) | RestoreError::Recovery(RecoveryError::Access(
            CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
        ))
    ) {
        session.close();
    }
}

struct Prepared<L> {
    snapshot: Snapshot,
    right: L,
    left: L,
    recorder: RestoreRecorder<FileSink>,
    prior_history: LockedRestoreHistory,
    locked: FileSink,
    historical: JournalReport,
}

fn prepare<B: RestoreAccessBackend>(
    store: &Path,
    request: &RestoreRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
) -> Result<Prepared<B::Lease>, RestoreError> {
    let auth = &request.authorization;
    context(auth, backend, cancellation)?;
    let locked = open_historical(auth.operation_id, store)?;
    let historical = locked.read_report(auth.operation_id)?;
    auth.verify_report(&historical)?;
    component_budget(&historical.manifest)?;
    if auth.key.request_id == historical.manifest.request_id {
        return Err(RestoreError::InvalidRequest);
    }
    let name = match &request.continuation {
        Some(binding) => continuation_filename(auth.operation_id, binding.sequence),
        None => restore_filename(auth.operation_id),
    };
    // Any existing target, even an empty file or dangling link, blocks reuse.
    match fs::statat(
        &locked.store.root().file,
        name.as_str(),
        fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(_) => return Err(RestoreError::AlreadyAttempted),
        Err(rustix::io::Errno::NOENT) => {}
        Err(_) => return Err(JournalError::Unavailable.into()),
    }
    let prior_history = LockedRestoreHistory::open(&locked, &historical)?;
    prior_history.verify_request(request)?;
    LockedRestoreHistory::check_handle_budget(
        &locked,
        prior_history.continuations.len() + usize::from(prior_history.history.is_some()) + 1,
    )?;
    if request.continuation.is_some()
        && super::super::sidecar_present(
            &locked,
            &super::super::reconciliation::filename(auth.operation_id),
        )?
    {
        return Err(JournalError::InvalidLog.into());
    }
    let left = backend.select(auth, ScopeRole::Source)?;
    if backend.inspect_selection(&left)? != auth.scope(ScopeRole::Source) {
        return Err(RecoveryError::RootChanged.into());
    }
    context(auth, backend, cancellation)?;
    let right = backend.select(auth, ScopeRole::Destination)?;
    if backend.inspect_selection(&right)? != auth.scope(ScopeRole::Destination) {
        return Err(RecoveryError::RootChanged.into());
    }
    context(auth, backend, cancellation)?;
    let left = backend.acquire(left)?;
    context(auth, backend, cancellation)?;
    if backend.inspect_active(&left)? != auth.scope(ScopeRole::Source) {
        return Err(RecoveryError::RootChanged.into());
    }
    let right = backend.acquire(right)?;
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    let (source_path, quarantine_path) = auth.roots();
    let source = AbsoluteChain::open(&source_path)?;
    let quarantine = AbsoluteChain::open(&quarantine_path)?;
    if object_key(&source.root().identity) != auth.source.object
        || object_key(&quarantine.root().identity) != auth.quarantine.object
    {
        return Err(RecoveryError::RootChanged.into());
    }
    verify_disjoint(&source, &quarantine)?;
    if chain_overlaps(&locked.store, &source) || chain_overlaps(&locked.store, &quarantine) {
        return Err(JournalError::InvalidStore.into());
    }
    prior_history.revalidate(&locked, &historical)?;
    let observed = prior_history.annotate(observe(
        auth,
        &historical,
        &source,
        &quarantine,
        cancellation,
    )?)?;
    if observed.review.entries != request.reviewed.entries
        || observed.review.restore_history != request.reviewed.restore_history
        || observed.review.continuations != request.reviewed.continuations
    {
        return Err(RestoreError::ObservationChanged);
    }
    let item = historical
        .manifest
        .items
        .iter()
        .find(|i| i.index == request.index)
        .ok_or(RestoreError::InvalidRequest)?;
    let snapshot = Snapshot::prepare(source, quarantine, item, &historical, cancellation)?;
    let preview = RestorePreview {
        request: request.clone(),
        metadata_sha256: metadata_digest(&snapshot.inventory, &snapshot.stamp, &snapshot.markers)?,
        bytes: item.bytes,
        entries: item.item_count,
        rule_id: item.rule_id.clone(),
    };
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    auth.verify_report(&locked.read_report(auth.operation_id)?)?;
    if backend.confirm_restore(&preview)? != FinalDecision::Approve {
        return Err(CleanupAccessError::Cancelled.into());
    }
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    prior_history.revalidate(&locked, &historical)?;
    if prior_history.annotate(observe(
        auth,
        &historical,
        &snapshot.source,
        &snapshot.quarantine,
        cancellation,
    )?)? != observed
    {
        return Err(RestoreError::ObservationChanged);
    }
    snapshot.verify_position(item, &historical, false, cancellation)?;
    auth.verify_report(&locked.read_report(auth.operation_id)?)?;
    let new_store = private_store(store)?;
    if new_store.root().identity != locked.store.root().identity {
        return Err(JournalError::InvalidStore.into());
    }
    let manifest = RestoreManifest {
        operation_id: auth.operation_id,
        journal_sha256: auth.journal_sha256.clone(),
        review_request_id: request.reviewed.request.key.request_id,
        session_id: auth.key.session_id,
        request_id: auth.key.request_id,
        item: item.clone(),
        metadata_sha256: preview.metadata_sha256,
        continuation: request.continuation.clone(),
    };
    manifest.validate(&historical)?;
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    prior_history.revalidate(&locked, &historical)?;
    // Reserve the complete create frame and maximum remaining two frames.
    let initial = frame(&RestoreRecord {
        version: manifest.version(),
        sequence: 0,
        previous: None,
        event: RestoreEvent::Create {
            manifest: Box::new(manifest.clone()),
        },
    })?
    .0
    .len();
    if initial > MAX_JOURNAL_BYTES - 1024
        || prior_history.total_bytes + initial + 1024 > MAX_RESTORE_HISTORY_BYTES
    {
        return Err(JournalError::Budget.into());
    }
    if request.continuation.is_some()
        && super::super::sidecar_present(
            &locked,
            &super::super::reconciliation::filename(auth.operation_id),
        )?
    {
        return Err(JournalError::InvalidLog.into());
    }
    let sink = create_file_sink(new_store, name, cancellation)?;
    let recorder = RestoreRecorder::create(sink, manifest, &historical)?;
    Ok(Prepared {
        recorder,
        prior_history,
        locked,
        historical,
        snapshot,
        right,
        left,
    })
}

impl CleanupSession {
    /// Prepare a single, separately confirmed restore journal. A new request
    /// is consumed before any interaction. The legacy entry point still has
    /// one attempt; an explicit V2 continuation is allowed only after a
    /// fully successful and freshly reviewed prefix. No file is moved.
    pub fn prepare_restore<'a, B: RestoreAccessBackend>(
        &'a mut self,
        store: &Path,
        request: &RestoreRequest,
        backend: &'a mut B,
        cancellation: &CancellationToken,
    ) -> Result<RestoreAttempt<'a, B>, RestoreError> {
        self.admit_request(request.authorization.key)?;
        let prepared = match prepare(store, request, backend, cancellation) {
            Ok(prepared) => prepared,
            Err(error) => {
                close_on_disconnect(self, &error);
                return Err(error);
            }
        };
        Ok(RestoreAttempt {
            recorder: prepared.recorder,
            prior_history: prepared.prior_history,
            locked: prepared.locked,
            historical: prepared.historical,
            snapshot: prepared.snapshot,
            request: request.clone(),
            right: prepared.right,
            left: prepared.left,
            session: self,
            backend,
            cancellation: cancellation.clone(),
        })
    }
}

impl CleanupSession {
    /// Restore exactly one separately re-selected and confirmed item using
    /// the direct-distribution path. The configured roots are fixed; no
    /// destination path, overwrite, retry or rollback option is exposed.
    /// A later V2 attempt requires a fresh review and separate confirmation.
    pub fn execute_restore<B: RestoreAccessBackend>(
        &mut self,
        config: &ConfiguredJournalStore,
        request: &RestoreRequest,
        backend: &mut B,
        cancellation: &CancellationToken,
    ) -> Result<RestoreOutcome, RestoreError> {
        config.check_unindexed(request.authorization.operation_id)?;
        let attempt = self.prepare_restore(&config.active.path, request, backend, cancellation)?;
        config.check_roots(&attempt.snapshot.source, &attempt.snapshot.quarantine)?;
        if config.active.root().identity != attempt.locked.store.root().identity {
            return Err(JournalError::InvalidStore.into());
        }
        let mut pending = attempt.begin()?;
        let attempt = &mut pending.0;
        // Intent is durable. No syscall is admitted if the final checks fail.
        let before = (|| -> Result<(), RestoreError> {
            config.check_unindexed(request.authorization.operation_id)?;
            config.check_roots(&attempt.snapshot.source, &attempt.snapshot.quarantine)?;
            attempt.live()?;
            attempt.snapshot.verify_position(
                &attempt.recorder.report.manifest.item,
                &attempt.historical,
                false,
                cancellation,
            )?;
            attempt.verify_live_receipt()?;
            check_cancel(cancellation)?;
            Ok(())
        })();
        if let Err(error) = before {
            close_on_disconnect(attempt.session, &error);
            attempt.append_checked(RestoreEvent::Result {
                outcome: RestoreOutcome::Unknown,
            })?;
            return Err(error);
        }
        let item = &attempt.recorder.report.manifest.item;
        let source = item.source.to_path();
        let quarantine = item.destination.to_path();
        let src = attempt
            .snapshot
            .source_parent
            .last(attempt.snapshot.source.root());
        let dst = attempt
            .snapshot
            .quarantine_parent
            .last(attempt.snapshot.quarantine.root());
        let result = fs::renameat_with(
            &dst.file,
            quarantine.file_name().ok_or(FilesystemError::InvalidPath)?,
            &src.file,
            source.file_name().ok_or(FilesystemError::InvalidPath)?,
            fs::RenameFlags::NOREPLACE,
        );
        // Reconcile the actual location, not the syscall return code alone.
        // Never roll back if the move or receipt is uncertain.
        if let Err(error) = config.check_unindexed(request.authorization.operation_id) {
            attempt.append_checked(RestoreEvent::Result {
                outcome: RestoreOutcome::Unknown,
            })?;
            return Err(error.into());
        }
        // The rename has returned; cancellation cannot erase its outcome.
        // Only the bounded observation runs with this fresh token.
        attempt.cancellation = CancellationToken::new();
        let expected = if result.is_ok() {
            RestoreOutcome::ObservedRestored
        } else {
            RestoreOutcome::ObservedNotRestored
        };
        pending.finish_expected(Some(expected))
    }
}

impl<'a, B: RestoreAccessBackend> RestoreAttempt<'a, B> {
    /// Read the new durable confirmation, not an execution permission.
    pub fn report(&self) -> &DurableRestoreReport {
        &self.recorder.report
    }

    fn live(&mut self) -> Result<(), RestoreError> {
        let auth = &self.request.authorization;
        context(auth, self.backend, &self.cancellation)?;
        check_active(auth, self.backend, &self.left, &self.right)?;
        auth.verify_report(&self.locked.read_report(auth.operation_id)?)?;
        self.prior_history.revalidate_except(
            &self.locked,
            &self.historical,
            self.request.continuation_sequence(),
        )?;
        self.verify_live_receipt()
    }

    fn verify_live_receipt(&self) -> Result<(), RestoreError> {
        let bytes = self.recorder.sink.read_bytes()?;
        if Sha256::digest(&bytes) != self.recorder.expected_bytes.clone().finalize() {
            return Err(JournalError::InvalidLog.into());
        }
        Ok(())
    }

    fn append_checked(&mut self, event: RestoreEvent) -> Result<(), RestoreError> {
        self.verify_live_receipt()?;
        self.recorder.append(event)?;
        self.verify_live_receipt()
            .map_err(|_| JournalError::PersistenceUncertain.into())
    }

    fn before_intent(&mut self) -> Result<(), RestoreError> {
        self.live()?;
        if self
            .prior_history
            .annotate(observe(
                &self.request.authorization,
                &self.historical,
                &self.snapshot.source,
                &self.snapshot.quarantine,
                &self.cancellation,
            )?)?
            .review
            .entries
            != self.request.reviewed.entries
        {
            return Err(RestoreError::ObservationChanged);
        }
        self.snapshot.verify_position(
            &self.recorder.report.manifest.item,
            &self.historical,
            false,
            &self.cancellation,
        )?;
        self.live()?;
        self.append_checked(RestoreEvent::Intent)?;
        Ok(())
    }

    /// Recheck the live scope, review and inventory, then sync the intent.
    /// Consumes the preparation even if it fails. No restore syscall exists.
    pub fn begin(mut self) -> Result<RestoreInFlight<'a, B>, RestoreError> {
        if let Err(error) = self.before_intent() {
            close_on_disconnect(self.session, &error);
            return Err(error);
        }
        Ok(RestoreInFlight(self))
    }
}

impl<B: RestoreAccessBackend> RestoreInFlight<'_, B> {
    fn observe_result(&mut self) -> Result<RestoreOutcome, RestoreError> {
        let a = &mut self.0;
        a.live()?;
        let item = &a.recorder.report.manifest.item;
        a.snapshot.source.revalidate()?;
        a.snapshot.quarantine.revalidate()?;
        verify_disjoint(&a.snapshot.source, &a.snapshot.quarantine)?;
        a.snapshot
            .source_parent
            .revalidate(a.snapshot.source.root())?;
        a.snapshot
            .quarantine_parent
            .revalidate(a.snapshot.quarantine.root())?;
        let path = item.source.to_path();
        let parent = a.snapshot.source_parent.last(a.snapshot.source.root());
        let occupied = observe_entry(
            parent,
            path.file_name().ok_or(FilesystemError::InvalidPath)?,
            &a.snapshot.source.root().identity,
        )?
        .is_some();
        a.snapshot
            .verify_position(item, &a.historical, occupied, &a.cancellation)?;
        if occupied {
            // Sync current object and both pinned parents before a positive
            // receipt. A platform sync failure is not a success.
            for file in [
                &a.snapshot.leaf.file,
                &parent.file,
                &a.snapshot
                    .quarantine_parent
                    .last(a.snapshot.quarantine.root())
                    .file,
            ] {
                file.sync_all()
                    .map_err(|_| JournalError::PersistenceUncertain)?;
            }
            a.snapshot
                .verify_position(item, &a.historical, true, &a.cancellation)?;
        }
        a.live()?;
        Ok(if occupied {
            RestoreOutcome::ObservedRestored
        } else {
            RestoreOutcome::ObservedNotRestored
        })
    }

    /// Observe the outcome without performing a move. On failed observation
    /// record Unknown when the private log is available, then return the error.
    /// No result alone authorizes another attempt. A separate V2 request
    /// requires a fresh, consistent review of the complete successful prefix.
    pub fn finish(self) -> Result<RestoreOutcome, RestoreError> {
        self.finish_expected(None)
    }

    fn finish_expected(
        mut self,
        expected: Option<RestoreOutcome>,
    ) -> Result<RestoreOutcome, RestoreError> {
        let observed = self.observe_result().and_then(|outcome| {
            if expected.is_some_and(|expected| expected != outcome) {
                Err(RestoreError::ObservationChanged)
            } else {
                Ok(outcome)
            }
        });
        match observed {
            Ok(outcome) => {
                self.0.append_checked(RestoreEvent::Result { outcome })?;
                Ok(outcome)
            }
            Err(error) => {
                close_on_disconnect(self.0.session, &error);
                // Never append even Unknown to a receipt that no longer
                // matches the live writer's exact prefix.
                self.0.append_checked(RestoreEvent::Result {
                    outcome: RestoreOutcome::Unknown,
                })?;
                Err(error)
            }
        }
    }
}
