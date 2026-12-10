//! Ordinary local desktop adapter for P4-B2. Only actual picker responses
//! and a separate visible UI confirmation are sent to the trusted worker.
//! The sandbox and synthetic acceptance builds cannot start this path.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use async_channel::{Receiver, Sender, TryRecvError};
#[cfg(target_os = "macos")]
use diskloom_cleanup::filesystem::{SystemTrashBackend, SystemTrashContext, SystemTrashRequest};
use diskloom_cleanup::{
    CancellationToken,
    access::{
        CleanupAccessError, CleanupRequest, CleanupSession, FinalDecision, LiveContext, RequestKey,
        ScopeEvidence, ScopeRole, WriteScopeBackend,
    },
    filesystem::{
        ConfiguredJournalStore, DurableCleanupJournal, JournalItemState, JournalReport,
        JournalStatus, JournalStoreInventory, JournalStoreReceiptKind, LocalDirectorySelection,
        RecoveryAccessBackend, RecoveryContext, RecoveryDisposition, RecoveryRequest,
        RecoveryReview, RestoreAccessBackend, RestoreOutcome, RestorePreview, RestoreRequest,
        SystemTrashReport, SystemTrashState,
    },
};
use uuid::Uuid;

use super::{activity::AuditOutcome, path_text::PathText};

pub(super) struct Confirmation {
    pub(super) title: &'static str,
    pub(super) action: &'static str,
    pub(super) lines: Vec<String>,
    pub(super) answer: Sender<bool>,
}

pub(super) enum Interaction {
    Select {
        title: String,
        expected: Option<PathBuf>,
        answer: Sender<Option<PathBuf>>,
    },
    Confirm(Confirmation),
}

struct Bridge {
    interaction: Sender<Interaction>,
    cancel: CancellationToken,
}

impl Bridge {
    fn wait<T>(&self, receiver: Receiver<T>) -> Result<T, CleanupAccessError> {
        loop {
            if self.cancel.is_cancelled() {
                return Err(CleanupAccessError::Cancelled);
            }
            match receiver.try_recv() {
                Ok(value) => return Ok(value),
                Err(TryRecvError::Closed) => return Err(CleanupAccessError::Disconnected),
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(15)),
            }
        }
    }

    fn select(
        &self,
        key: RequestKey,
        role: ScopeRole,
        expected: Option<PathBuf>,
    ) -> Result<LocalDirectorySelection, CleanupAccessError> {
        let title = match role {
            ScopeRole::Source => "重新选择原扫描目录",
            ScopeRole::Destination => "选择独立的同卷隔离目录",
        }
        .to_owned();
        let (answer, receiver) = async_channel::bounded(1);
        self.interaction
            .send_blocking(Interaction::Select {
                title,
                expected: expected.clone(),
                answer,
            })
            .map_err(|_| CleanupAccessError::Disconnected)?;
        let path = self.wait(receiver)?.ok_or(CleanupAccessError::Cancelled)?;
        if expected.is_some_and(|expected| expected != path) {
            return Err(CleanupAccessError::ScopeMismatch);
        }
        LocalDirectorySelection::observe(key, role, &path)
    }

    fn confirm(
        &self,
        title: &'static str,
        action: &'static str,
        lines: Vec<String>,
    ) -> Result<FinalDecision, CleanupAccessError> {
        let (answer, receiver) = async_channel::bounded(1);
        self.interaction
            .send_blocking(Interaction::Confirm(Confirmation {
                title,
                action,
                lines,
                answer,
            }))
            .map_err(|_| CleanupAccessError::Disconnected)?;
        Ok(if self.wait(receiver)? {
            FinalDecision::Approve
        } else {
            FinalDecision::Cancel
        })
    }

    fn connected(&self) -> bool {
        !self.interaction.is_closed()
    }
}

fn path(path: &Path) -> String {
    PathText::new(path).text
}

struct MoveBackend<'a> {
    bridge: &'a Bridge,
    request: &'a CleanupRequest,
    operation: Uuid,
}

impl WriteScopeBackend for MoveBackend<'_> {
    type Selection = LocalDirectorySelection;
    type Lease = LocalDirectorySelection;

    fn live_context(&mut self) -> Result<LiveContext<'_>, CleanupAccessError> {
        // The UI admitted this exact frozen plan and freezes context changes
        // until the worker exits. Any invalidation cancels the shared token.
        Ok(LiveContext {
            session_id: self.request.key().session_id,
            plan: self.request.plan(),
            scan_grant: self.request.scan_grant(),
            scan_idle: true,
            reviewed: true,
            connected: self.bridge.connected(),
        })
    }

    fn select(
        &mut self,
        request: &CleanupRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError> {
        if request != self.request {
            return Err(CleanupAccessError::InvalidRequest);
        }
        let expected = (role == ScopeRole::Source).then(|| request.plan().root().to_owned());
        self.bridge.select(request.key(), role, expected)
    }
    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError> {
        selection.evidence()
    }
    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError> {
        selection.evidence()?;
        Ok(selection)
    }
    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError> {
        lease.evidence()
    }

    fn final_confirmation(
        &mut self,
        request: &CleanupRequest,
        source: &ScopeEvidence,
        destination: &ScopeEvidence,
    ) -> Result<FinalDecision, CleanupAccessError> {
        let mut lines = vec![
            format!("操作编号：{}", self.operation),
            format!("原扫描目录：{}", path(&source.path)),
            format!("同卷隔离目录：{}", path(&destination.path)),
            format!(
                "已完成实时预检：{} 项，逻辑长度 {} 字节；隔离不会立即释放这些磁盘空间。",
                request.plan().entries().len(),
                request.plan().assessment().logical_bytes
            ),
        ];
        for entry in request.plan().entries() {
            let finding = entry.finding();
            let target = destination
                .path
                .join(self.operation.to_string())
                .join(entry.source_index().to_string())
                .join(
                    finding
                        .path
                        .file_name()
                        .ok_or(CleanupAccessError::InvalidRequest)?,
                );
            lines.push(format!(
                "原位置：{}\n隔离位置：{}\n{} 字节 · 规则 {}",
                path(&finding.path),
                path(&target),
                finding.bytes,
                finding.rule_id
            ));
        }
        lines.push("只移动上述目录，不覆盖、不永久删除。确认后会再次检查身份和规则。".to_owned());
        self.bridge.confirm("独立执行确认", "确认隔离移动", lines)
    }
}

#[cfg(target_os = "macos")]
struct TrashBackend<'a> {
    bridge: &'a Bridge,
    request: &'a SystemTrashRequest,
    operation: Uuid,
}

#[cfg(target_os = "macos")]
impl SystemTrashBackend for TrashBackend<'_> {
    fn live_context(&mut self) -> Result<SystemTrashContext<'_>, CleanupAccessError> {
        Ok(SystemTrashContext {
            session_id: self.request.key().session_id,
            plan: self.request.plan(),
            scan_idle: true,
            reviewed: true,
            connected: self.bridge.connected(),
        })
    }

    fn select_source(
        &mut self,
        request: &SystemTrashRequest,
    ) -> Result<LocalDirectorySelection, CleanupAccessError> {
        if request != self.request {
            return Err(CleanupAccessError::InvalidRequest);
        }
        self.bridge.select(
            request.key(),
            ScopeRole::Source,
            Some(request.plan().root().to_owned()),
        )
    }

    fn confirm(
        &mut self,
        request: &SystemTrashRequest,
        source: &ScopeEvidence,
    ) -> Result<FinalDecision, CleanupAccessError> {
        if request != self.request {
            return Err(CleanupAccessError::InvalidRequest);
        }
        let finding = request.plan().entries()[0].finding();
        self.bridge.confirm(
            "独立系统回收站确认", "确认移入系统回收站",
            vec![
                format!("操作编号：{}", self.operation),
                format!("原扫描目录：{}", path(&source.path)),
                format!("原位置：{}\n{} 字节 · 规则 {}", path(&finding.path), finding.bytes, finding.rule_id),
                "目标：macOS 系统回收站，实际名称由系统决定；仅处理这一项。".into(),
                "不永久删除、不清空回收站、不自动重试。应用不提供系统回收站自动恢复；如需恢复，请使用系统回收站。".into(),
                "移入回收站不会立即释放磁盘空间。确认后重新检查文件身份和规则。".into(),
            ],
        )
    }
}

pub(super) fn trash_status(state: SystemTrashState) -> &'static str {
    match state {
        SystemTrashState::VerifiedMoved => "已验证移入系统回收站",
        SystemTrashState::NotAttempted => "未调用系统回收站",
        SystemTrashState::Uncertain => "系统回收站结果不确定，请人工核对",
    }
}

struct RecoveryBackend<'a> {
    bridge: &'a Bridge,
    request: &'a RecoveryRequest,
}

impl RecoveryAccessBackend for RecoveryBackend<'_> {
    type Selection = LocalDirectorySelection;
    type Lease = LocalDirectorySelection;

    fn live_context(&mut self) -> Result<RecoveryContext, CleanupAccessError> {
        Ok(RecoveryContext {
            key: self.request.key(),
            operation_id: self.request.operation_id(),
            journal_sha256: self.request.journal_sha256().to_owned(),
            connected: self.bridge.connected(),
            scan_idle: true,
        })
    }
    fn select(
        &mut self,
        request: &RecoveryRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError> {
        if request != self.request {
            return Err(CleanupAccessError::InvalidRequest);
        }
        let (source, destination) = request.roots();
        self.bridge.select(
            request.key(),
            role,
            Some(if role == ScopeRole::Source {
                source
            } else {
                destination
            }),
        )
    }
    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError> {
        selection.evidence()
    }
    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError> {
        selection.evidence()?;
        Ok(selection)
    }
    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError> {
        lease.evidence()
    }
    fn final_review(
        &mut self,
        review: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        let mut lines = vec!["本次仅复核位置，不会恢复、移动或删除文件。".to_owned()];
        for entry in review.entries() {
            lines.push(format!(
                "{}\n原位置：{}\n隔离位置：{}",
                disposition(entry.disposition),
                path(&entry.source),
                path(&entry.quarantine)
            ));
        }
        self.bridge.confirm("独立恢复复核", "确认位置复核", lines)
    }
}
impl RestoreAccessBackend for RecoveryBackend<'_> {
    fn confirm_restore(
        &mut self,
        preview: &RestorePreview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        let (source, quarantine) = preview.paths();
        let (bytes, entries) = preview.statistics();
        self.bridge.confirm(
            "独立恢复确认",
            "确认恢复这一项",
            vec![
                format!("恢复到原位置：{}", path(source)),
                format!("当前隔离位置：{}", path(quarantine)),
                format!(
                    "当前统计：{bytes} 字节，{entries} 个目录项；规则 {}",
                    preview.rule_id()
                ),
                "原位置必须仍不存在；冲突或不确定时停止，不会覆盖现有文件。".to_owned(),
            ],
        )
    }
}

pub(super) fn disposition(value: RecoveryDisposition) -> &'static str {
    match value {
        RecoveryDisposition::ObservedAtSource => "原位置",
        RecoveryDisposition::ObservedInQuarantine => "已在隔离区",
        RecoveryDisposition::ObservedRestored => "已恢复",
        RecoveryDisposition::RestoreStoppedInQuarantine => "恢复停止，仍在隔离区",
        RecoveryDisposition::RestoreUncertain => "恢复结果待核对",
        RecoveryDisposition::Missing => "位置缺失，需调查",
        RecoveryDisposition::Conflict => "位置冲突，需调查",
    }
}

pub(super) fn item_status(value: JournalItemState) -> &'static str {
    match value {
        JournalItemState::Pending => "未尝试",
        JournalItemState::Moved => "记录为已隔离",
        JournalItemState::NotMoved => "验证未移动",
        JournalItemState::InFlight | JournalItemState::Uncertain => "结果待核对",
    }
}
pub(super) fn journal_status(value: JournalStatus) -> &'static str {
    match value {
        JournalStatus::Pending => "尚未完成",
        JournalStatus::Completed => "移动记录完成",
        JournalStatus::Stopped => "已停止",
        JournalStatus::Interrupted => "历史任务中断",
        JournalStatus::NeedsReconciliation => "结果待核对",
    }
}

pub(super) fn key() -> RequestKey {
    RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    }
}

pub(super) enum Job {
    Move {
        id: Uuid,
        request: Box<CleanupRequest>,
    },
    #[cfg(target_os = "macos")]
    Trash {
        id: Uuid,
        request: Box<SystemTrashRequest>,
    },
    List,
    InspectTrash(Uuid),
    Inspect(Uuid),
    Review(Uuid),
    Restore(Box<RestoreRequest>),
}

impl Job {
    pub(super) fn operation(&self) -> Option<Uuid> {
        match self {
            Self::Move { id, .. }
            | Self::Inspect(id)
            | Self::InspectTrash(id)
            | Self::Review(id) => Some(*id),
            #[cfg(target_os = "macos")]
            Self::Trash { id, .. } => Some(*id),
            Self::Restore(request) => Some(request.authorization().operation_id()),
            Self::List => None,
        }
    }
    pub(super) fn audit_action(&self) -> &'static str {
        match self {
            Self::Move { .. } => "同卷隔离",
            #[cfg(target_os = "macos")]
            Self::Trash { .. } => "系统回收站",
            Self::List => "读取清理历史",
            Self::Inspect(_) | Self::InspectTrash(_) => "查看持久收据",
            Self::Review(_) => "恢复位置复核",
            Self::Restore(_) => "恢复单项",
        }
    }

    pub(super) fn mutation_root(&self) -> Option<PathBuf> {
        match self {
            Self::Move { request, .. } => Some(request.plan().root().to_owned()),
            #[cfg(target_os = "macos")]
            Self::Trash { request, .. } => Some(request.plan().root().to_owned()),
            Self::Restore(request) => Some(request.authorization().roots().0),
            _ => None,
        }
    }

    fn initializes_store(&self) -> bool {
        match self {
            Self::Move { .. } => true,
            #[cfg(target_os = "macos")]
            Self::Trash { .. } => true,
            _ => false,
        }
    }

    pub(super) fn mutates(&self) -> bool {
        self.mutation_root().is_some()
    }
}

#[derive(Default)]
pub(super) struct WorkerOutput {
    pub(super) opened: bool,
    pub(super) receipt: Option<JournalReport>,
    pub(super) review: Option<RecoveryReview>,
    pub(super) ids: Option<Vec<Uuid>>,
    pub(super) trash_ids: Option<Vec<Uuid>>,
    pub(super) trash_receipt: Option<SystemTrashReport>,
    pub(super) status: String,
    pub(super) audit_outcome: AuditOutcome,
}

pub(super) fn run(
    home: &Path,
    initialize: bool,
    job: Job,
    interaction: Sender<Interaction>,
    cancel: CancellationToken,
) -> WorkerOutput {
    let bridge = Bridge {
        interaction,
        cancel: cancel.clone(),
    };
    let mut output = WorkerOutput {
        audit_outcome: AuditOutcome::Verified,
        ..WorkerOutput::default()
    };
    let mutates = job.mutates();
    let result = (|| -> Result<(), String> {
        if cancel.is_cancelled() {
            return Err("操作已取消".to_owned());
        }
        let config =
            ConfiguredJournalStore::open_local(home, initialize && job.initializes_store())
                .map_err(|e| format!("私有收据存储不可用：{e}"))?;
        output.opened = true;
        match job {
            Job::List => {
                let inventory =
                    JournalStoreInventory::inspect_existing(config.active_path(), &cancel)
                        .map_err(|e| e.to_string())?;
                config.revalidate().map_err(|e| e.to_string())?;
                if !inventory.namespace_consistent() {
                    return Err("收据命名空间存在不一致，请人工核查".to_owned());
                }
                output.ids = Some(
                    inventory
                        .entries()
                        .iter()
                        .filter(|entry| entry.kind() == JournalStoreReceiptKind::Move)
                        .map(|entry| entry.operation_id())
                        .collect(),
                );
                output.trash_ids = Some(
                    inventory
                        .entries()
                        .iter()
                        .filter(|entry| entry.kind() == JournalStoreReceiptKind::SystemTrash)
                        .map(|entry| entry.operation_id())
                        .collect(),
                );
                output.status = format!(
                    "已读取 {} 个历史操作",
                    output.ids.as_ref().unwrap().len() + output.trash_ids.as_ref().unwrap().len()
                );
            }
            Job::InspectTrash(id) => {
                let receipt =
                    SystemTrashReport::inspect_existing(&config, id).map_err(|e| e.to_string())?;
                output.status = format!("历史回收站操作 {id} · {}", trash_status(receipt.state()));
                output.trash_receipt = Some(receipt);
            }
            #[cfg(target_os = "macos")]
            Job::Trash { id, request } => {
                let mut session =
                    CleanupSession::new(request.key().session_id).map_err(|e| e.to_string())?;
                let mut backend = TrashBackend {
                    bridge: &bridge,
                    request: &request,
                    operation: id,
                };
                let result =
                    session.execute_system_trash(&config, id, &request, &mut backend, &cancel);
                output.trash_receipt = SystemTrashReport::inspect_existing(&config, id).ok();
                config.revalidate().map_err(|e| e.to_string())?;
                match (result, &output.trash_receipt) {
                    (Ok(expected), Some(actual)) if expected == *actual => {
                        output.audit_outcome = match actual.state() {
                            SystemTrashState::VerifiedMoved => AuditOutcome::Verified,
                            SystemTrashState::NotAttempted => AuditOutcome::Stopped,
                            SystemTrashState::Uncertain => AuditOutcome::Uncertain,
                        };
                        output.status =
                            format!("{} · 请重新只读扫描", trash_status(actual.state()));
                    }
                    (Ok(_), _) => return Err("系统回收站结果缺少可验证收据，请人工核对".into()),
                    (Err(e), _) => return Err(format!("系统回收站操作停止：{e}；请核对持久收据")),
                }
            }
            Job::Inspect(id) => {
                let receipt = DurableCleanupJournal::inspect_existing(config.active_path(), id)
                    .map_err(|e| e.to_string())?;
                config.revalidate().map_err(|e| e.to_string())?;
                output.status = format!("历史操作 {id} · {}", journal_status(receipt.status()));
                output.receipt = Some(receipt);
            }
            Job::Move { id, request } => {
                let mut session =
                    CleanupSession::new(request.key().session_id).map_err(|e| e.to_string())?;
                let mut backend = MoveBackend {
                    bridge: &bridge,
                    request: &request,
                    operation: id,
                };
                let result =
                    session.execute_quarantine(&config, id, &request, &mut backend, &cancel);
                // Read durable evidence after the writer and all guards return.
                output.receipt =
                    DurableCleanupJournal::inspect_existing(config.active_path(), id).ok();
                config.revalidate().map_err(|e| e.to_string())?;
                match (result, &output.receipt) {
                    (Ok(_), Some(receipt)) if receipt.status() == JournalStatus::Completed => {
                        output.status = format!(
                            "隔离完成 · {} 项 · 请重新只读扫描",
                            receipt.entries().count()
                        );
                    }
                    (Ok(_), _) => return Err("执行结果尚无可验证的完整收据，请人工核对".to_owned()),
                    (Err(error), _) => {
                        return Err(format!("隔离停止：{error}；以持久收据及位置复核为准"));
                    }
                }
            }
            Job::Review(id) => {
                let receipt = DurableCleanupJournal::inspect_existing(config.active_path(), id)
                    .map_err(|e| e.to_string())?;
                let request = RecoveryRequest::new(key(), &receipt).map_err(|e| e.to_string())?;
                let mut session =
                    CleanupSession::new(request.key().session_id).map_err(|e| e.to_string())?;
                let mut backend = RecoveryBackend {
                    bridge: &bridge,
                    request: &request,
                };
                output.receipt = Some(receipt);
                let review = session
                    .probe_recovery(config.active_path(), &request, &mut backend, &cancel)
                    .map_err(|e| e.to_string())?;
                config.revalidate().map_err(|e| e.to_string())?;
                output.review = Some(review);
                output.status = "已完成位置复核；恢复仍需重新选择双根和独立确认".to_owned();
            }
            Job::Restore(request) => {
                let id = request.authorization().operation_id();
                let mut session = CleanupSession::new(request.authorization().key().session_id)
                    .map_err(|e| e.to_string())?;
                let mut backend = RecoveryBackend {
                    bridge: &bridge,
                    request: request.authorization(),
                };
                let result = session.execute_restore(&config, &request, &mut backend, &cancel);
                output.receipt =
                    DurableCleanupJournal::inspect_existing(config.active_path(), id).ok();
                config.revalidate().map_err(|e| e.to_string())?;
                match result {
                    Ok(RestoreOutcome::ObservedRestored) => {
                        output.status =
                            "已验证恢复 · 请重新扫描；如需恢复下一项，请重新复核".to_owned()
                    }
                    Ok(RestoreOutcome::ObservedNotRestored) => {
                        output.audit_outcome = AuditOutcome::Stopped;
                        output.status = "验证未恢复，已停止；请核对收据".to_owned()
                    }
                    Ok(RestoreOutcome::Unknown) => {
                        return Err("恢复结果不确定，请人工核对，不会重试".to_owned());
                    }
                    Err(error) => return Err(format!("恢复停止：{error}；请重新复核实际位置")),
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        output.audit_outcome = if mutates {
            AuditOutcome::Uncertain
        } else {
            AuditOutcome::Failed
        };
        output.status = error;
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskloom_core::{
        ScanEvent, ScanRequest,
        cleanup::{CleanupDestination, CleanupPlan, CleanupReportState},
    };
    use diskloom_scanner::{ScanControl, scan};
    use std::{fs, os::unix::fs::DirBuilderExt};

    struct Fixture {
        base: PathBuf,
        home: PathBuf,
        source: PathBuf,
        quarantine: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let base = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("volsift-b3-test-{}", Uuid::new_v4()));
            fs::DirBuilder::new().mode(0o700).create(&base).unwrap();
            let f = Self {
                home: base.join("home"),
                source: base.join("source"),
                quarantine: base.join("quarantine"),
                base,
            };
            fs::DirBuilder::new().mode(0o700).create(&f.home).unwrap();
            fs::create_dir(&f.quarantine).unwrap();
            for (name, bytes) in [("a", b"alpha".as_slice()), ("b", b"beta".as_slice())] {
                let parent = f.source.join(name);
                fs::create_dir_all(parent.join("target")).unwrap();
                fs::write(parent.join("Cargo.toml"), b"[package]\nname='fixture'\n").unwrap();
                fs::write(parent.join("target/artifact"), bytes).unwrap();
            }
            f
        }
        fn plan(&self) -> CleanupPlan {
            let mut findings = Vec::new();
            let mut complete = false;
            scan(
                &ScanRequest::new(vec![self.source.clone()]),
                &ScanControl::new(),
                |event| match event {
                    ScanEvent::Finding(finding) => findings.push(finding),
                    ScanEvent::Completed { completeness, .. } => {
                        complete = completeness.is_complete()
                    }
                    _ => {}
                },
            )
            .unwrap();
            assert!(complete);
            assert_eq!(findings.len(), 2);
            CleanupPlan::build(
                Some(&self.source),
                15,
                CleanupReportState::Complete,
                &findings,
                &[0, 1],
                CleanupDestination::Quarantine,
            )
            .unwrap()
        }
        fn unchanged(&self) {
            assert_eq!(
                fs::read(self.source.join("a/target/artifact")).unwrap(),
                b"alpha"
            );
            assert_eq!(
                fs::read(self.source.join("b/target/artifact")).unwrap(),
                b"beta"
            );
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            // Only this freshly created UUID fixture.
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn drive(
        f: &Fixture,
        job: Job,
        initialize: bool,
        approve: bool,
    ) -> (WorkerOutput, usize, usize) {
        let (tx, rx) = async_channel::bounded(1);
        let cancel = CancellationToken::new();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| run(&f.home, initialize, job, tx, cancel));
            let mut picks = 0;
            let mut confirmations = 0;
            while let Ok(event) = rx.recv_blocking() {
                match event {
                    Interaction::Select {
                        expected, answer, ..
                    } => {
                        let selected = expected.unwrap_or_else(|| f.quarantine.clone());
                        assert!(selected == f.source || selected == f.quarantine);
                        picks += 1;
                        answer.send_blocking(Some(selected)).unwrap();
                    }
                    Interaction::Confirm(prompt) => {
                        assert!(!prompt.lines.is_empty());
                        assert!(
                            prompt
                                .lines
                                .iter()
                                .any(|line| line.contains(f.source.to_str().unwrap()))
                        );
                        assert!(
                            prompt
                                .lines
                                .iter()
                                .any(|line| line.contains(f.quarantine.to_str().unwrap()))
                        );
                        confirmations += 1;
                        prompt.answer.send_blocking(approve).unwrap();
                    }
                }
            }
            (worker.join().unwrap(), picks, confirmations)
        })
    }

    #[test]
    fn background_job_keeps_both_request_variants_indirect() {
        assert!(std::mem::size_of::<Job>() <= 64);
    }

    #[test]
    fn desktop_worker_actual_move_history_review_and_v1_v2_restore_round_trip() {
        let f = Fixture::new();
        let id = Uuid::new_v4();
        let request = CleanupRequest::new_local(key(), f.plan()).unwrap();
        let (out, picks, confirmations) = drive(
            &f,
            Job::Move {
                id,
                request: Box::new(request),
            },
            true,
            true,
        );
        assert_eq!((picks, confirmations), (2, 1));
        let receipt = out.receipt.expect(&out.status);
        assert_eq!(receipt.status(), JournalStatus::Completed);
        let entries: Vec<_> = receipt.entries().collect();
        for (_, source, quarantine, state) in &entries {
            assert_eq!(*state, JournalItemState::Moved);
            assert!(!source.exists());
            assert!(quarantine.join("artifact").is_file());
        }
        let (out, picks, confirmations) = drive(&f, Job::List, false, false);
        assert_eq!((picks, confirmations), (0, 0));
        assert_eq!(out.ids, Some(vec![id]));
        let (out, _, _) = drive(&f, Job::Inspect(id), false, false);
        assert_eq!(out.receipt.unwrap().status(), JournalStatus::Completed);
        for (index, source, quarantine, _) in entries {
            let (out, picks, confirmations) = drive(&f, Job::Review(id), false, true);
            assert_eq!((picks, confirmations), (2, 1));
            let review = out.review.expect(&out.status);
            let request = if review.restore_history().is_none() {
                RestoreRequest::new(key(), &review, index)
            } else {
                RestoreRequest::continuation(key(), &review, index)
            }
            .unwrap();
            let (out, picks, confirmations) =
                drive(&f, Job::Restore(Box::new(request)), false, true);
            assert_eq!((picks, confirmations), (2, 1));
            assert!(out.status.starts_with("已验证恢复"), "{}", out.status);
            assert!(source.join("artifact").is_file());
            assert!(!quarantine.exists());
        }
        f.unchanged();
    }

    #[test]
    fn desktop_worker_declines_and_never_moves_on_wrong_selection_or_cancel() {
        let f = Fixture::new();
        let id = Uuid::new_v4();
        let request = CleanupRequest::new_local(key(), f.plan()).unwrap();
        let (out, picks, confirmations) = drive(
            &f,
            Job::Move {
                id,
                request: Box::new(request),
            },
            true,
            false,
        );
        assert_eq!((picks, confirmations), (2, 1));
        assert!(out.receipt.is_none());
        f.unchanged();
        assert_eq!(fs::read_dir(&f.quarantine).unwrap().count(), 0);
        let (tx, rx) = async_channel::bounded(1);
        let cancel = CancellationToken::new();
        let request = CleanupRequest::new_local(key(), f.plan()).unwrap();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                run(
                    &f.home,
                    false,
                    Job::Move {
                        id: Uuid::new_v4(),
                        request: Box::new(request),
                    },
                    tx,
                    cancel.clone(),
                )
            });
            let Interaction::Select { answer, .. } = rx.recv_blocking().unwrap() else {
                panic!("expected picker")
            };
            answer.send_blocking(Some(f.quarantine.clone())).unwrap();
            assert!(worker.join().unwrap().receipt.is_none());
        });
        f.unchanged();
        let request = CleanupRequest::new_local(key(), f.plan()).unwrap();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                run(
                    &f.home,
                    false,
                    Job::Move {
                        id: Uuid::new_v4(),
                        request: Box::new(request),
                    },
                    tx,
                    cancel.clone(),
                )
            });
            let Interaction::Select { answer, .. } = rx.recv_blocking().unwrap() else {
                panic!("expected picker")
            };
            cancel.cancel();
            drop(answer);
            assert!(worker.join().unwrap().receipt.is_none());
        });
        f.unchanged();
        assert_eq!(fs::read_dir(&f.quarantine).unwrap().count(), 0);
    }
}
