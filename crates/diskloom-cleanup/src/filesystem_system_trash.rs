//! Native macOS Trash is a different destination and receipt format from
//! quarantine. No legacy path-based Trash, removal, restore, or retry fallback.
//! The system chooses the final name. Historical receipts never grant access.

use super::{ConfiguredJournalStore, JournalError, checked_path, digest, open_file_sink};
use crate::receipt::NativePath;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

const VERSION: u32 = 1;

fn filename(id: Uuid) -> String {
    format!("{id}.trash-v1")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    version: u32,
    operation: Uuid,
    session: Uuid,
    request: Uuid,
    report_revision: u64,
    root: NativePath,
    source: NativePath,
    device: u64,
    inode: u64,
    source_index: usize,
    rule_id: String,
    bytes: u64,
    item_count: u64,
}

impl Intent {
    fn validate(&self, id: Uuid) -> Result<(), JournalError> {
        let root = checked_path(&self.root)?;
        let source = checked_path(&self.source)?;
        if self.version != VERSION
            || id.is_nil()
            || self.operation != id
            || self.session.is_nil()
            || self.request.is_nil()
            || self.inode == 0
            || self.rule_id.is_empty()
            || self.rule_id.len() > 256
            || super::relative_names(&root, &source, false).is_err()
        {
            return Err(JournalError::InvalidManifest);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Outcome {
    NotAttempted,
    VerifiedMoved {
        location: NativePath,
    },
    Uncertain {
        reported_location: Option<NativePath>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRecord {
    version: u32,
    operation: Uuid,
    previous: String,
    outcome: Outcome,
}

/// The historical result of one independently confirmed native Trash attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemTrashState {
    /// The native API was not called; other processes may have changed the source.
    NotAttempted,
    /// The returned destination and original absence were verified at execution.
    VerifiedMoved,
    /// A durable intent has no verified outcome. Never resume it automatically.
    Uncertain,
}

/// Descriptive, read-only native Trash receipt. Not a quarantine journal or
/// authority to restore, remove or re-execute an operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemTrashReport {
    intent: Intent,
    outcome: Option<Outcome>,
}

impl SystemTrashReport {
    /// Exact operation UUID.
    pub fn operation_id(&self) -> Uuid {
        self.intent.operation
    }

    /// Historical original source, for presentation only.
    pub fn source(&self) -> PathBuf {
        self.intent.source.to_path()
    }

    /// System-returned location, possibly unverified. Check state before display.
    pub fn reported_location(&self) -> Option<PathBuf> {
        match &self.outcome {
            Some(Outcome::VerifiedMoved { location }) => Some(location.to_path()),
            Some(Outcome::Uncertain { reported_location }) => {
                reported_location.as_ref().map(NativePath::to_path)
            }
            _ => None,
        }
    }

    /// Historical observation, not a claim about the current filesystem.
    pub fn state(&self) -> SystemTrashState {
        match self.outcome {
            Some(Outcome::NotAttempted) => SystemTrashState::NotAttempted,
            Some(Outcome::VerifiedMoved { .. }) => SystemTrashState::VerifiedMoved,
            _ => SystemTrashState::Uncertain,
        }
    }

    /// Inspect the exact operation in the existing bound private store.
    pub fn inspect_existing(
        config: &ConfiguredJournalStore,
        id: Uuid,
    ) -> Result<Self, JournalError> {
        config.check_unindexed(id)?;
        let sink = open_file_sink(
            ConfiguredJournalStore::reopen(&config.active)?,
            filename(id),
        )?;
        let report = replay(&sink.read_bytes()?, id)?;
        config.revalidate()?;
        Ok(report)
    }
}

fn decode<T: serde::de::DeserializeOwned + Serialize>(
    line: &[u8],
) -> Result<(T, String), JournalError> {
    if line.len() <= 65 || line[64] != b' ' {
        return Err(JournalError::InvalidLog);
    }
    let payload = &line[65..];
    let checksum = digest(payload);
    if checksum.as_bytes() != &line[..64] {
        return Err(JournalError::InvalidLog);
    }
    let record = serde_json::from_slice(payload).map_err(|_| JournalError::InvalidLog)?;
    if serde_json::to_vec(&record).map_err(|_| JournalError::InvalidLog)? != payload {
        return Err(JournalError::InvalidLog);
    }
    Ok((record, checksum))
}

fn replay(bytes: &[u8], id: Uuid) -> Result<SystemTrashReport, JournalError> {
    if !bytes.ends_with(b"\n") || bytes.len() > super::MAX_JOURNAL_BYTES {
        return Err(JournalError::InvalidLog);
    }
    let mut lines = bytes[..bytes.len() - 1].split(|b| *b == b'\n');
    let (intent, checksum): (Intent, _) = decode(lines.next().ok_or(JournalError::InvalidLog)?)?;
    intent.validate(id)?;
    let outcome = if let Some(line) = lines.next() {
        let (result, _): (ResultRecord, _) = decode(line)?;
        if result.version != VERSION || result.operation != id || result.previous != checksum {
            return Err(JournalError::InvalidLog);
        }
        match &result.outcome {
            Outcome::VerifiedMoved { location } => {
                let location = checked_path(location)?;
                let root = checked_path(&intent.root)?;
                if location.starts_with(&root) || root.starts_with(&location) {
                    return Err(JournalError::InvalidLog);
                }
            }
            Outcome::Uncertain {
                reported_location: Some(location),
            } => {
                checked_path(location)?;
            }
            _ => {}
        }
        Some(result.outcome)
    } else {
        None
    };
    if lines.next().is_some() {
        return Err(JournalError::InvalidLog);
    }
    Ok(SystemTrashReport { intent, outcome })
}

#[cfg(any(target_os = "macos", test))]
mod execution {
    use super::super::super::super::{
        CandidateStamp, FilesystemError, Identity, require_absent, verify_disjoint,
    };
    use super::super::super::{
        Budget, Identities, PlanLimits, PlanPreflightError, PreparedCleanupPlan, inventory,
        rule_evidence,
    };
    use super::super::{
        AbsoluteChain, CancellationToken, LocalDirectorySelection, Sink, chain_overlaps,
        create_file_sink, frame, object_key,
    };
    use super::*;
    use crate::access::{
        CleanupAccessError, CleanupSession, FinalDecision, RequestKey, ScopeEvidence, ScopeRole,
    };
    use diskloom_core::cleanup::{CleanupDestination, CleanupPlan};
    use std::path::Path;

    /// Single-item, local-only native Trash request, separate from the dual-scope quarantine request.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SystemTrashRequest {
        key: RequestKey,
        plan: CleanupPlan,
    }

    impl SystemTrashRequest {
        /// Freeze an exact reviewed SystemTrash plan. Initial support is one candidate.
        pub fn new(key: RequestKey, plan: CleanupPlan) -> Result<Self, CleanupAccessError> {
            if key.session_id.is_nil()
                || key.request_id.is_nil()
                || plan.destination() != CleanupDestination::SystemTrash
                || !plan.assessment().can_confirm()
                || plan.entries().len() != 1
                || !plan.root().is_absolute()
                || plan
                    .root()
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                || plan.entries()[0].finding().path.components().any(|c| {
                    let n = c.as_os_str();
                    n == ".Trash" || n == ".Trashes" || n == ".volsift-cleanup-v1"
                })
            {
                return Err(CleanupAccessError::InvalidRequest);
            }
            Ok(Self { key, plan })
        }
        /// Request identity.
        pub fn key(&self) -> RequestKey {
            self.key
        }
        /// Exact frozen plan.
        pub fn plan(&self) -> &CleanupPlan {
            &self.plan
        }
    }

    /// Trusted local UI state, not write authority or an IPC request.
    pub struct SystemTrashContext<'a> {
        /// Locally generated active session identity.
        pub session_id: Uuid,
        /// Current reviewed plan.
        pub plan: &'a CleanupPlan,
        /// Scan worker has exited.
        pub scan_idle: bool,
        /// Selection is still reviewed.
        pub reviewed: bool,
        /// Interaction channel remains connected.
        pub connected: bool,
    }

    /// Only a trusted local UI adapter may implement this contract.
    /// No public caller-supplied filesystem mutation callback.
    pub trait SystemTrashBackend {
        /// Re-observe the actual frozen local context.
        fn live_context(&mut self) -> Result<SystemTrashContext<'_>, CleanupAccessError>;
        /// Explicitly select the original source directory again.
        fn select_source(
            &mut self,
            request: &SystemTrashRequest,
        ) -> Result<LocalDirectorySelection, CleanupAccessError>;
        /// Independent approval of the exact source and native system Trash destination.
        fn confirm(
            &mut self,
            request: &SystemTrashRequest,
            source: &ScopeEvidence,
        ) -> Result<FinalDecision, CleanupAccessError>;
    }

    /// Fail-closed native Trash coordination errors.
    #[derive(Debug, thiserror::Error)]
    pub enum SystemTrashError {
        /// Local selection, review, cancellation or context failed.
        #[error(transparent)]
        Access(#[from] CleanupAccessError),
        /// Current source observation does not match the frozen plan.
        #[error(transparent)]
        Preflight(#[from] PlanPreflightError),
        /// Durable intent/result cannot be established.
        #[error(transparent)]
        Journal(#[from] JournalError),
        /// Filesystem identity, mount or boundary check failed.
        #[error(transparent)]
        Filesystem(#[from] FilesystemError),
    }

    fn context<B: SystemTrashBackend>(
        request: &SystemTrashRequest,
        backend: &mut B,
        cancel: &CancellationToken,
    ) -> Result<(), SystemTrashError> {
        if cancel.is_cancelled() {
            return Err(CleanupAccessError::Cancelled.into());
        }
        let live = backend.live_context()?;
        if !live.connected {
            return Err(CleanupAccessError::Disconnected.into());
        }
        if live.session_id != request.key.session_id {
            return Err(CleanupAccessError::SessionMismatch.into());
        }
        if !live.scan_idle || !live.reviewed || live.plan != &request.plan {
            return Err(CleanupAccessError::ScanContextChanged.into());
        }
        if cancel.is_cancelled() {
            return Err(CleanupAccessError::Cancelled.into());
        }
        Ok(())
    }

    fn check_store(
        config: &ConfiguredJournalStore,
        source: &AbsoluteChain,
        id: Uuid,
    ) -> Result<(), SystemTrashError> {
        config.check_unindexed(id)?;
        for protected in [&config.active, &config.archive, &config.index]
            .into_iter()
            .chain(config.binding.iter().map(|binding| &binding.root))
        {
            if chain_overlaps(source, protected) {
                return Err(JournalError::InvalidStore.into());
            }
        }
        Ok(())
    }

    fn check_moved(
        config: &ConfiguredJournalStore,
        id: Uuid,
        prepared: &PreparedCleanupPlan,
        location: &Path,
    ) -> Result<(), SystemTrashError> {
        let candidate = &prepared.candidates[0];
        let entry = &prepared.plan.entries()[0];
        let finding = entry.finding();
        let name = finding
            .path
            .file_name()
            .ok_or(FilesystemError::InvalidPath)?;
        let destination = AbsoluteChain::open(location)?;
        verify_disjoint(&prepared.source, &destination)?;
        check_store(config, &destination, id)?;
        let check = || -> Result<(), SystemTrashError> {
            prepared.source.revalidate()?;
            candidate.parent.revalidate(prepared.source.root())?;
            destination.revalidate()?;
            let parent = candidate.parent.last(prepared.source.root());
            require_absent(parent, name)?;
            let moved = destination.root();
            let stamp = CandidateStamp::read(&moved.file)?;
            if moved.identity != candidate.leaf.identity
                || (stamp.mode, stamp.modified, stamp.bytes)
                    != (
                        candidate.stamp.mode,
                        candidate.stamp.modified,
                        candidate.stamp.bytes,
                    )
            {
                return Err(PlanPreflightError::ObservationChanged.into());
            }
            let cancel = CancellationToken::new(); // observation only, not permission for another move
            if rule_evidence(parent, finding, &prepared.source.root().identity, &cancel)?
                != candidate.markers
            {
                return Err(PlanPreflightError::ObservationChanged.into());
            }
            let mut budget = Budget::new(prepared.limits);
            let mut identities = Identities::protect_roots(&prepared.source, &prepared.quarantine);
            if inventory(
                moved,
                finding,
                entry.source_index(),
                &prepared.source.root().identity,
                &mut budget,
                &mut identities,
                &cancel,
            )? != candidate.inventory
                || CandidateStamp::read(&moved.file)? != stamp
            {
                return Err(PlanPreflightError::ObservationChanged.into());
            }
            require_absent(parent, name)?;
            destination.revalidate()?;
            Ok(())
        };
        check()?;
        let parent = candidate.parent.last(prepared.source.root());
        let target_parent = destination
            .dirs
            .get(
                destination
                    .dirs
                    .len()
                    .checked_sub(2)
                    .ok_or(FilesystemError::InvalidPath)?,
            )
            .ok_or(FilesystemError::InvalidPath)?;
        for file in [&candidate.leaf.file, &parent.file, &target_parent.file] {
            file.sync_all()
                .map_err(|_| JournalError::PersistenceUncertain)?;
        }
        check()?;
        config.revalidate()?;
        Ok(())
    }

    // The private closure is available only inside this module for deterministic
    // tests; production calls the system implementation below, never a plugin.
    fn execute_with<B: SystemTrashBackend>(
        session: &mut CleanupSession,
        config: &ConfiguredJournalStore,
        id: Uuid,
        request: &SystemTrashRequest,
        backend: &mut B,
        cancel: &CancellationToken,
        native: impl FnOnce(&Path, &Identity, &CancellationToken) -> Option<PathBuf>,
    ) -> Result<SystemTrashReport, SystemTrashError> {
        session.admit_request(request.key)?;
        let result = execute_once(config, id, request, backend, cancel, native);
        if matches!(
            result,
            Err(SystemTrashError::Access(
                CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
            ))
        ) {
            session.close();
        }
        result
    }

    fn execute_once<B: SystemTrashBackend>(
        config: &ConfiguredJournalStore,
        id: Uuid,
        request: &SystemTrashRequest,
        backend: &mut B,
        cancel: &CancellationToken,
        native: impl FnOnce(&Path, &Identity, &CancellationToken) -> Option<PathBuf>,
    ) -> Result<SystemTrashReport, SystemTrashError> {
        if id.is_nil() {
            return Err(CleanupAccessError::InvalidRequest.into());
        }
        config.check_unindexed(id)?;
        context(request, backend, cancel)?;
        let selection = backend.select_source(request)?;
        let source = selection.evidence()?;
        if source.key != request.key
            || source.role != ScopeRole::Source
            || source.path != request.plan.root()
        {
            return Err(CleanupAccessError::ScopeMismatch.into());
        }
        let prepared = PreparedCleanupPlan::inspect_with_protected_root(
            request.plan.clone(),
            config.active_path(),
            CleanupDestination::SystemTrash,
            PlanLimits::default(),
            cancel,
        )?;
        if object_key(&prepared.source.root().identity) != (source.device, source.inode) {
            return Err(CleanupAccessError::IdentityChanged.into());
        }
        let live = |backend: &mut B| -> Result<(), SystemTrashError> {
            context(request, backend, cancel)?;
            if selection.evidence()? != source {
                return Err(CleanupAccessError::IdentityChanged.into());
            }
            check_store(config, &prepared.source, id)?;
            context(request, backend, cancel)
        };
        live(backend)?;
        if backend.confirm(request, &source)? != FinalDecision::Approve {
            return Err(CleanupAccessError::Cancelled.into());
        }
        live(backend)?;
        prepared.revalidate(cancel)?;
        let entry = &prepared.plan.entries()[0];
        let finding = entry.finding();
        let identity = &prepared.candidates[0].leaf.identity;
        let intent = Intent {
            version: VERSION,
            operation: id,
            session: request.key.session_id,
            request: request.key.request_id,
            report_revision: prepared.plan.report_revision(),
            root: NativePath::from_path(&source.path),
            source: NativePath::from_path(&finding.path),
            device: identity.device,
            inode: identity.inode,
            source_index: entry.source_index(),
            rule_id: finding.rule_id.clone(),
            bytes: finding.bytes,
            item_count: finding.item_count,
        };
        intent.validate(id)?;
        let mut sink = create_file_sink(
            ConfiguredJournalStore::reopen(&config.active)?,
            filename(id),
            cancel,
        )?;
        let (mut expected, previous) = frame(&intent)?;
        sink.append(&expected)?;
        if sink.read_bytes()? != expected {
            return Err(JournalError::PersistenceUncertain.into());
        }
        // An intent without a terminal record is always uncertain after restart.
        // Once the native API is entered, neither cancel nor error is a retry.
        let before = live(backend)
            .and_then(|()| prepared.revalidate(cancel).map_err(Into::into))
            .and_then(|()| {
                if sink.read_bytes()? != expected {
                    return Err(JournalError::PersistenceUncertain.into());
                }
                if cancel.is_cancelled() {
                    return Err(CleanupAccessError::Cancelled.into());
                }
                Ok(())
            });
        let outcome = match before {
            Err(_) => Outcome::NotAttempted,
            Ok(()) => {
                let location = native(&finding.path, identity, cancel);
                match location {
                    Some(location)
                        if checked_path(&NativePath::from_path(&location)).is_ok()
                            && check_moved(config, id, &prepared, &location).is_ok() =>
                    {
                        Outcome::VerifiedMoved {
                            location: NativePath::from_path(&location),
                        }
                    }
                    other => Outcome::Uncertain {
                        reported_location: other
                            .map(|path| NativePath::from_path(&path))
                            .filter(|path| checked_path(path).is_ok()),
                    },
                }
            }
        };
        if sink.read_bytes()? != expected {
            return Err(JournalError::PersistenceUncertain.into());
        }
        let (bytes, _) = frame(&ResultRecord {
            version: VERSION,
            operation: id,
            previous,
            outcome,
        })?;
        sink.append(&bytes)?;
        expected.extend_from_slice(&bytes);
        if sink.read_bytes()? != expected {
            return Err(JournalError::PersistenceUncertain.into());
        }
        config.revalidate()?;
        Ok(replay(&expected, id)?)
    }

    #[cfg(target_os = "macos")]
    fn native_trash(
        root: &Path,
        path: &Path,
        identity: &Identity,
        cancel: &CancellationToken,
    ) -> Option<PathBuf> {
        use objc2::rc::autoreleasepool;
        use objc2_foundation::{
            NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSURL,
        };
        autoreleasepool(|_| {
            // The short-lived file-reference URL identifies the object rather
            // than a replacement at its old pathname. Never persist this URL.
            // Refuse failure; no path URL fallback. It is not an atomic
            // source-location check and cannot defeat hostile same-UID races.
            let manager = NSFileManager::defaultManager();
            // Limit the first adapter to the existing standard user Trash on
            // the source's mount. Do not create it, infer .Trash from HOME,
            // or attempt an external-volume or copy/delete fallback.
            let trash_url = manager
                .URLForDirectory_inDomain_appropriateForURL_create_error(
                    NSSearchPathDirectory::TrashDirectory,
                    NSSearchPathDomainMask::UserDomainMask,
                    None,
                    false,
                )
                .ok()?;
            let trash_path = trash_url.to_file_path()?;
            let trash = AbsoluteChain::open(&trash_path).ok()?;
            let source = AbsoluteChain::open(root).ok()?;
            verify_disjoint(&source, &trash).ok()?;
            if !trash.root().identity.same_mount(identity) {
                return None;
            }
            let url = NSURL::from_directory_path(path)?;
            let reference = url.fileReferenceURL()?;
            let actual = reference.filePathURL()?.to_file_path()?;
            if actual != path
                || AbsoluteChain::open(&actual).ok()?.root().identity != *identity
                || cancel.is_cancelled()
            {
                return None;
            }
            trash.revalidate().ok()?;
            source.revalidate().ok()?;
            if cancel.is_cancelled() {
                return None;
            }
            let mut location = None;
            manager
                .trashItemAtURL_resultingItemURL_error(&reference, Some(&mut location))
                .ok()?;
            let location = location?.to_file_path()?;
            // The OS can rename the item; never predict or construct its
            // basename. Only accept the returned location inside the same
            // previously pinned Trash. No application-side move follows.
            trash.revalidate().ok()?;
            super::super::relative_names(&trash.path, &location, false).ok()?;
            Some(location)
        })
    }

    #[cfg(target_os = "macos")]
    impl CleanupSession {
        /// Execute one native system Trash request after independent local consent.
        /// The resulting location is determined by the OS, never a guessed Trash path.
        pub fn execute_system_trash<B: SystemTrashBackend>(
            &mut self,
            config: &ConfiguredJournalStore,
            id: Uuid,
            request: &SystemTrashRequest,
            backend: &mut B,
            cancel: &CancellationToken,
        ) -> Result<SystemTrashReport, SystemTrashError> {
            execute_with(
                self,
                config,
                id,
                request,
                backend,
                cancel,
                |path, identity, cancel| {
                    native_trash(request.plan().root(), path, identity, cancel)
                },
            )
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use diskloom_core::{Finding, ScanEvent, ScanRequest, cleanup::CleanupReportState};
        use diskloom_scanner::{ScanControl, scan};
        use std::{fs, os::unix::fs::MetadataExt};

        #[cfg(target_os = "macos")]
        mod cargo_tests {
            include!("filesystem_cargo_temp_trash_tests.rs");
        }

        struct Fixture {
            _temp: tempfile::TempDir,
            home: PathBuf,
            source: PathBuf,
            candidate: PathBuf,
            destination: PathBuf,
        }
        impl Fixture {
            fn new() -> Self {
                let temp = tempfile::tempdir().unwrap();
                let home = temp.path().canonicalize().unwrap();
                let source = home.join("source");
                let candidate = source.join("project/target");
                let destination = home.join("fixture-trash");
                fs::create_dir_all(&candidate).unwrap();
                fs::create_dir(&destination).unwrap();
                fs::write(
                    candidate.parent().unwrap().join("Cargo.toml"),
                    b"[package]\nname='fixture'\n",
                )
                .unwrap();
                fs::write(candidate.join("artifact"), b"fixture").unwrap();
                Self {
                    _temp: temp,
                    home,
                    source,
                    candidate,
                    destination,
                }
            }
            fn request(&self) -> SystemTrashRequest {
                let mut findings: Vec<Finding> = Vec::new();
                let mut complete = false;
                scan(
                    &ScanRequest::new(vec![self.source.clone()]),
                    &ScanControl::new(),
                    |event| match event {
                        ScanEvent::Finding(f) => findings.push(f),
                        ScanEvent::Completed { completeness, .. } => {
                            complete = completeness.is_complete()
                        }
                        _ => {}
                    },
                )
                .unwrap();
                assert!(complete);
                assert_eq!(findings.len(), 1);
                let plan = CleanupPlan::build(
                    Some(&self.source),
                    1,
                    CleanupReportState::Complete,
                    &findings,
                    &[0],
                    CleanupDestination::SystemTrash,
                )
                .unwrap();
                SystemTrashRequest::new(
                    RequestKey {
                        session_id: Uuid::new_v4(),
                        request_id: Uuid::new_v4(),
                    },
                    plan,
                )
                .unwrap()
            }
        }
        struct Backend {
            request: SystemTrashRequest,
            source: PathBuf,
            consent: FinalDecision,
            changed: bool,
        }
        impl SystemTrashBackend for Backend {
            fn live_context(&mut self) -> Result<SystemTrashContext<'_>, CleanupAccessError> {
                Ok(SystemTrashContext {
                    session_id: self.request.key().session_id,
                    plan: self.request.plan(),
                    scan_idle: true,
                    reviewed: true,
                    connected: true,
                })
            }
            fn select_source(
                &mut self,
                request: &SystemTrashRequest,
            ) -> Result<LocalDirectorySelection, CleanupAccessError> {
                LocalDirectorySelection::observe(request.key(), ScopeRole::Source, &self.source)
            }
            fn confirm(
                &mut self,
                request: &SystemTrashRequest,
                _: &ScopeEvidence,
            ) -> Result<FinalDecision, CleanupAccessError> {
                if self.changed {
                    fs::write(
                        request.plan().entries()[0].finding().path.join("artifact"),
                        b"changed after approval",
                    )
                    .unwrap();
                }
                Ok(self.consent)
            }
        }
        fn backend(f: &Fixture, request: &SystemTrashRequest) -> Backend {
            Backend {
                request: request.clone(),
                source: f.source.clone(),
                consent: FinalDecision::Approve,
                changed: false,
            }
        }

        #[test]
        fn system_trash_intent_decline_stale_and_replay_never_call_native() {
            let f = Fixture::new();
            let config = ConfiguredJournalStore::open_local(&f.home, true).unwrap();
            let request = f.request();
            let mut b = backend(&f, &request);
            b.consent = FinalDecision::Cancel;
            let mut session = CleanupSession::new(request.key().session_id).unwrap();
            let id = Uuid::new_v4();
            let c = CancellationToken::new();
            assert!(
                execute_with(
                    &mut session,
                    &config,
                    id,
                    &request,
                    &mut b,
                    &c,
                    |_, _, _| panic!("native must not run")
                )
                .is_err()
            );
            assert!(fs::read_dir(config.active_path()).unwrap().next().is_none());
            b.consent = FinalDecision::Approve;
            assert!(matches!(
                execute_with(
                    &mut session,
                    &config,
                    id,
                    &request,
                    &mut b,
                    &c,
                    |_, _, _| panic!("replayed")
                ),
                Err(SystemTrashError::Access(CleanupAccessError::Replay))
            ));
            let mut session = CleanupSession::new(request.key().session_id).unwrap();
            b.changed = true;
            assert!(
                execute_with(
                    &mut session,
                    &config,
                    id,
                    &request,
                    &mut b,
                    &c,
                    |_, _, _| panic!("stale")
                )
                .is_err()
            );
            assert!(f.candidate.exists());
            assert!(fs::read_dir(config.active_path()).unwrap().next().is_none());
        }

        #[test]
        fn system_trash_intent_observation_and_history_are_separate() {
            let f = Fixture::new();
            let config = ConfiguredJournalStore::open_local(&f.home, true).unwrap();
            let request = f.request();
            let mut b = backend(&f, &request);
            let mut session = CleanupSession::new(request.key().session_id).unwrap();
            let id = Uuid::new_v4();
            let target = f.destination.join("system-chosen-name");
            let inode = fs::metadata(&f.candidate).unwrap().ino();
            let c = CancellationToken::new();
            let r = execute_with(
                &mut session,
                &config,
                id,
                &request,
                &mut b,
                &c,
                |path, _, _| {
                    let receipt = fs::read(config.active_path().join(filename(id))).unwrap();
                    assert_eq!(
                        replay(&receipt, id).unwrap().state(),
                        SystemTrashState::Uncertain
                    );
                    fs::rename(path, &target).unwrap(); // fixture-only observation test, not native Trash
                    Some(target.clone())
                },
            )
            .unwrap();
            assert_eq!(r.state(), SystemTrashState::VerifiedMoved);
            assert_eq!(r.reported_location(), Some(target.clone()));
            assert_eq!(fs::metadata(&target).unwrap().ino(), inode);
            assert_eq!(fs::read(target.join("artifact")).unwrap(), b"fixture");
            assert_eq!(SystemTrashReport::inspect_existing(&config, id).unwrap(), r);
            assert!(
                super::super::super::DurableCleanupJournal::inspect_existing(
                    config.active_path(),
                    id
                )
                .is_err()
            );
            let inventory = super::super::super::JournalStoreInventory::inspect_existing(
                config.active_path(),
                &c,
            )
            .unwrap();
            assert!(inventory.namespace_consistent());
            assert_eq!(
                inventory.entries()[0].kind(),
                super::super::super::JournalStoreReceiptKind::SystemTrash
            );
            let receipt_path = config.active_path().join(filename(id));
            let original = fs::read(&receipt_path).unwrap();
            let first_end = original.iter().position(|b| *b == b'\n').unwrap() + 1;
            assert_eq!(
                replay(&original[..first_end], id).unwrap().state(),
                SystemTrashState::Uncertain
            );
            assert!(replay(&original[..original.len() - 1], id).is_err());
            let mut corrupted = original;
            corrupted[0] ^= 1;
            assert!(replay(&corrupted, id).is_err());
        }

        #[test]
        fn system_trash_native_failure_is_uncertain_and_never_retried() {
            let f = Fixture::new();
            let config = ConfiguredJournalStore::open_local(&f.home, true).unwrap();
            let request = f.request();
            let mut b = backend(&f, &request);
            let mut session = CleanupSession::new(request.key().session_id).unwrap();
            let id = Uuid::new_v4();
            let c = CancellationToken::new();
            let r = execute_with(
                &mut session,
                &config,
                id,
                &request,
                &mut b,
                &c,
                |_, _, _| None,
            )
            .unwrap();
            assert_eq!(r.state(), SystemTrashState::Uncertain);
            assert!(f.candidate.exists());
            assert!(
                execute_with(
                    &mut session,
                    &config,
                    id,
                    &request,
                    &mut b,
                    &c,
                    |_, _, _| panic!("replayed")
                )
                .is_err()
            );
        }

        // Never invoked automatically on an interactive developer machine.
        #[cfg(target_os = "macos")]
        #[test]
        #[ignore = "native Trash mutation of disposable GitHub-hosted macOS fixture only"]
        fn actual_native_system_trash_fixture() {
            assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
            assert_eq!(
                std::env::var("RUNNER_ENVIRONMENT").as_deref(),
                Ok("github-hosted")
            );
            assert_eq!(std::env::var("RUNNER_OS").as_deref(), Ok("macOS"));
            let f = Fixture::new();
            let config = ConfiguredJournalStore::open_local(&f.home, true).unwrap();
            let request = f.request();
            let mut b = backend(&f, &request);
            let mut session = CleanupSession::new(request.key().session_id).unwrap();
            let id = Uuid::new_v4();
            let inode = fs::metadata(&f.candidate).unwrap().ino();
            let r = session
                .execute_system_trash(&config, id, &request, &mut b, &CancellationToken::new())
                .unwrap();
            assert_eq!(r.state(), SystemTrashState::VerifiedMoved, "{r:?}");
            let location = r.reported_location().unwrap();
            assert!(!f.candidate.exists());
            assert_eq!(fs::metadata(&location).unwrap().ino(), inode);
            assert_eq!(fs::read(location.join("artifact")).unwrap(), b"fixture");
            assert_eq!(SystemTrashReport::inspect_existing(&config, id).unwrap(), r);
            // Leave only our synthetic item in the disposable runner's Trash;
            // never empty, inspect unrelated items or permanently remove anything.
            println!(
                "native_system_trash_verified: operation={id} inode={inode} source_absent=true content_match=true"
            );
            cargo_tests::native();
        }
    }
}

#[cfg(any(target_os = "macos", test))]
pub use execution::{SystemTrashBackend, SystemTrashContext, SystemTrashError, SystemTrashRequest};
