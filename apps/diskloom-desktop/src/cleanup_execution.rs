//! Local cleanup task lifecycle. The old path-based trash executor is not
//! a fallback for the confirmed direct-distribution path.

use diskloom_cleanup::CancellationToken;
use gpui_kit::Context;
use uuid::Uuid;

use super::{ActivityKind, DiskloomApp};

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
use {
    super::cleanup_direct::{self, Confirmation, Interaction, Job, WorkerOutput},
    diskloom_cleanup::{
        access::CleanupRequest,
        filesystem::{
            JournalReport, MAX_DIRECT_CLEANUP_ITEMS, RecoveryReview, RestoreRequest,
            SystemTrashReport,
        },
    },
    diskloom_core::cleanup::CleanupDestination,
    gpui_kit::{AppContext as _, PathPromptOptions},
    std::path::PathBuf,
};

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
pub(super) struct DirectUi {
    home: Option<PathBuf>,
    opened: bool,
    rescan_root: Option<PathBuf>,
    pub(super) job: Option<Uuid>,
    audit_action: Option<&'static str>,
    audit_operation: Option<Uuid>,
    pub(super) confirmation: Option<Confirmation>,
    pub(super) receipt: Option<JournalReport>,
    pub(super) review: Option<RecoveryReview>,
    pub(super) history_ids: Vec<Uuid>,
    pub(super) trash_ids: Vec<Uuid>,
    pub(super) trash_receipt: Option<SystemTrashReport>,
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
impl DirectUi {
    pub(super) fn store_path(&self) -> Option<PathBuf> {
        self.home
            .as_ref()
            .map(|home| home.join(".volsift-cleanup-v1"))
    }
}

pub(super) struct CleanupExecution {
    pub(super) running: bool,
    pub(super) cancellation: Option<CancellationToken>,
    pub(super) operation_id: Option<Uuid>,
    pub(super) rescan_required: bool,
    pub(super) status: Option<String>,
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        not(feature = "mas-sandbox")
    ))]
    pub(super) direct: DirectUi,
}

impl CleanupExecution {
    pub(super) fn new() -> Self {
        Self {
            running: false,
            cancellation: None,
            operation_id: None,
            rescan_required: false,
            status: None,
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            direct: DirectUi {
                home: std::env::home_dir(),
                opened: false,
                rescan_root: None,
                job: None,
                audit_action: None,
                audit_operation: None,
                confirmation: None,
                receipt: None,
                review: None,
                history_ids: Vec::new(),
                trash_ids: Vec::new(),
                trash_receipt: None,
            },
        }
    }

    pub(super) fn clear_for_new_report(&mut self) {
        if self.running {
            return;
        }
        self.operation_id = None;
        self.rescan_required = false;
        self.status = None;
        // Retain durable evidence across a new scan, never reuse an old
        // recovery review as consent for a later action.
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        {
            self.direct.review = None;
            self.direct.rescan_root = None;
        }
    }

    pub(super) fn status_label(&self) -> Option<String> {
        self.status.clone()
    }

    pub(super) fn cancel_pending(&mut self) {
        if let Some(token) = &self.cancellation {
            token.cancel();
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        if let Some(prompt) = self.direct.confirmation.take() {
            let _ = prompt.answer.try_send(false);
        }
    }
}

impl DiskloomApp {
    pub(super) fn cleanup_execution_can_start(&self) -> bool {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        {
            self.direct_action_available()
                && !self.cleanup_execution.rescan_required
                && self.cleanup_review.confirmed
                && self.cleanup_plan_is_current()
                && self
                    .cleanup_review
                    .plan
                    .as_ref()
                    .is_some_and(|plan| match plan.destination() {
                        CleanupDestination::Quarantine => {
                            !plan.entries().is_empty()
                                && plan.entries().len() <= MAX_DIRECT_CLEANUP_ITEMS
                        }
                        CleanupDestination::SystemTrash => {
                            cfg!(target_os = "macos") && plan.entries().len() == 1
                        }
                    })
        }
        #[cfg(not(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        )))]
        {
            false
        }
    }

    pub(super) fn cleanup_execution_is_active(&self) -> bool {
        self.cleanup_execution.running
    }

    pub(super) fn begin_cleanup_execution(
        &mut self,
        _window: &gpui_kit::Window,
        _cx: &mut Context<Self>,
    ) {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        {
            if !self.cleanup_execution_can_start() {
                return;
            }
            let Some(plan) = self.cleanup_review.plan.clone() else {
                return;
            };
            #[cfg(target_os = "macos")]
            if plan.destination() == CleanupDestination::SystemTrash {
                let request = match diskloom_cleanup::filesystem::SystemTrashRequest::new(
                    cleanup_direct::key(),
                    plan,
                ) {
                    Ok(request) => request,
                    Err(error) => {
                        self.cleanup_execution.status = Some(error.to_string());
                        _cx.notify();
                        return;
                    }
                };
                self.start_direct_job(
                    Job::Trash {
                        id: Uuid::new_v4(),
                        request: Box::new(request),
                    },
                    _window,
                    _cx,
                );
                return;
            }
            let request = match CleanupRequest::new_local(cleanup_direct::key(), plan) {
                Ok(request) => request,
                Err(error) => {
                    self.cleanup_execution.status = Some(error.to_string());
                    return;
                }
            };
            self.start_direct_job(
                Job::Move {
                    id: Uuid::new_v4(),
                    request: Box::new(request),
                },
                _window,
                _cx,
            );
        }
    }

    pub(super) fn cancel_cleanup_execution(&mut self) {
        if self.cleanup_execution.running {
            self.cleanup_execution.cancel_pending();
            self.cleanup_execution.status =
                Some("正在取消；等待后台任务退出，已尝试条目仍需核对".to_owned());
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            self.record_direct_activity(
                ActivityKind::CleanupCancelRequested,
                "用户请求取消；等待后台退出，不代表未修改文件".to_owned(),
            );
            #[cfg(not(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            )))]
            self.record_activity(
                ActivityKind::CleanupCancelRequested,
                "用户请求取消".to_owned(),
                None,
                None,
            );
        }
    }

    pub(super) fn request_cleanup_rescan(
        &mut self,
        _window: &gpui_kit::Window,
        _cx: &mut Context<Self>,
    ) {
        if self.cleanup_execution.running || !self.cleanup_execution.rescan_required {
            return;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        {
            if let Some(root) = &self.cleanup_execution.direct.rescan_root
                && self.root_path.as_deref() != Some(root.as_path())
            {
                self.cleanup_execution.status =
                    Some("请重新选择原扫描目录，再启动只读扫描".to_owned());
                self.choose_directory(_cx);
                return;
            }
            if !self.can_start_scan() {
                self.choose_directory(_cx);
                return;
            }
            let operation = self.cleanup_execution.operation_id;
            self.start_scan(_window, _cx);
            if self.scanning {
                self.record_activity(
                    ActivityKind::CleanupRescan,
                    "清理或恢复后已启动只读扫描".to_owned(),
                    self.scan_activity_id,
                    operation,
                );
            }
        }
        _cx.notify();
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
impl DiskloomApp {
    pub(super) fn direct_action_available(&self) -> bool {
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        if self.background_blocks_work() {
            return false;
        }
        !cfg!(feature = "ui-acceptance")
            && !self.acceptance_fixture
            && !self.scanning
            && !self.choosing_directory
            && !self.cleanup_execution.running
            && !self.settings.busy
            && self.cleanup_execution.direct.home.is_some()
    }

    pub(super) fn load_cleanup_history(
        &mut self,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self.direct_action_available() {
            self.start_direct_job(Job::List, window, cx);
        }
    }

    pub(super) fn inspect_cleanup_history(
        &mut self,
        id: Uuid,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self.direct_action_available() && self.cleanup_execution.direct.history_ids.contains(&id)
        {
            self.start_direct_job(Job::Inspect(id), window, cx);
        }
    }

    pub(super) fn inspect_trash_history(
        &mut self,
        id: Uuid,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self.direct_action_available() && self.cleanup_execution.direct.trash_ids.contains(&id) {
            self.start_direct_job(Job::InspectTrash(id), window, cx);
        }
    }

    pub(super) fn begin_recovery_review(
        &mut self,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.direct_action_available() {
            return;
        }
        if let Some(id) = self
            .cleanup_execution
            .direct
            .receipt
            .as_ref()
            .map(JournalReport::operation_id)
        {
            self.start_direct_job(Job::Review(id), window, cx);
        }
    }

    pub(super) fn begin_direct_restore(
        &mut self,
        index: usize,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if !self.direct_action_available() {
            return;
        }
        let Some(review) = &self.cleanup_execution.direct.review else {
            return;
        };
        let request = if review.restore_history().is_none() {
            RestoreRequest::new(cleanup_direct::key(), review, index)
        } else {
            RestoreRequest::continuation(cleanup_direct::key(), review, index)
        };
        match request {
            Ok(request) => self.start_direct_job(Job::Restore(Box::new(request)), window, cx),
            Err(error) => {
                self.cleanup_execution.status = Some(format!("恢复未启动：{error}"));
                cx.notify();
            }
        }
    }

    fn record_direct_activity(&mut self, kind: ActivityKind, message: String) {
        let state = &self.cleanup_execution.direct;
        let action = state.audit_action.unwrap_or("清理相关任务");
        self.record_activity(
            kind,
            format!("{action} · {message}"),
            state.job,
            state.audit_operation,
        );
    }

    fn direct_job_current(&self, job: Uuid) -> bool {
        self.cleanup_execution.running && self.cleanup_execution.direct.job == Some(job)
    }

    pub(super) fn answer_cleanup_confirmation(
        &mut self,
        job: Uuid,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.direct_job_current(job) {
            return;
        }
        let Some(prompt) = self.cleanup_execution.direct.confirmation.take() else {
            return;
        };
        let cancelled = self
            .cleanup_execution
            .cancellation
            .as_ref()
            .is_none_or(CancellationToken::is_cancelled);
        let sent = prompt.answer.try_send(approved && !cancelled).is_ok();
        if sent {
            self.record_direct_activity(
                if approved && !cancelled {
                    ActivityKind::CleanupConfirmation
                } else {
                    ActivityKind::CleanupDeclined
                },
                if approved && !cancelled {
                    "独立确认已提交；仍须实时检查，不代表已执行".to_owned()
                } else {
                    "已拒绝独立确认；等待后台退出".to_owned()
                },
            );
        }
        self.cleanup_execution.status = Some(if approved && !cancelled {
            "确认已提交；正在重新检查并处理".to_owned()
        } else {
            "已拒绝本次确认；等待后台退出".to_owned()
        });
        cx.notify();
    }

    fn start_direct_job(&mut self, job: Job, window: &gpui_kit::Window, cx: &mut Context<Self>) {
        if !self.direct_action_available() {
            return;
        }
        let Some(home) = self.cleanup_execution.direct.home.clone() else {
            return;
        };
        let window = window.window_handle();
        let token = Uuid::new_v4();
        let operation = job.operation();
        let mutates = job.mutates();
        let initialize = !self.cleanup_execution.direct.opened;
        let cancel = CancellationToken::new();
        let worker_cancel = cancel.clone();
        let ui_cancel = cancel.clone();
        let (sender, receiver) = async_channel::bounded(1);
        self.cleanup_execution.running = true;
        self.cleanup_execution.cancellation = Some(cancel);
        self.cleanup_execution.direct.job = Some(token);
        self.cleanup_execution.direct.audit_action = Some(job.audit_action());
        self.cleanup_execution.direct.audit_operation = operation;
        let detail = job.mutation_root().map_or_else(
            || "任务已受理；未开始文件写入".to_owned(),
            |root| {
                format!(
                    "任务已受理；等待独立确认 · 原扫描目录：{}",
                    super::path_text::PathText::new(&root).text
                )
            },
        );
        self.record_direct_activity(ActivityKind::CleanupStarted, detail);
        self.cleanup_execution.direct.confirmation = None;
        self.cleanup_execution.direct.review = None;
        if mutates {
            self.cleanup_execution.operation_id = operation;
            self.cleanup_execution.direct.rescan_root = job.mutation_root();
        }
        if operation.is_some_and(|id| {
            self.cleanup_execution
                .direct
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.operation_id() != id)
        }) {
            self.cleanup_execution.direct.receipt = None;
        }
        if operation.is_some_and(|id| {
            self.cleanup_execution
                .direct
                .trash_receipt
                .as_ref()
                .is_some_and(|r| r.operation_id() != id)
        }) {
            self.cleanup_execution.direct.trash_receipt = None;
        }
        self.cleanup_execution.status = Some("正在准备私有收据和实时检查".to_owned());
        let worker = cx.background_spawn(async move {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cleanup_direct::run(&home, initialize, job, sender, worker_cancel)
            }))
            .unwrap_or_else(|_| WorkerOutput {
                status: "后台任务异常退出；请核对持久收据，不能视为未执行".to_owned(),
                ..WorkerOutput::default()
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(interaction) = receiver.recv().await {
                match interaction {
                    Interaction::Select {
                        title,
                        expected,
                        answer,
                    } => {
                        let selection = this
                            .update(cx, |this, cx| {
                                if !this.direct_job_current(token) || ui_cancel.is_cancelled() {
                                    return None;
                                }
                                let message = expected.as_ref().map_or_else(
                                    || title.clone(),
                                    |path| {
                                        format!(
                                            "{title}：{}",
                                            super::path_text::PathText::new(path).text
                                        )
                                    },
                                );
                                this.cleanup_execution.status = Some(message.clone());
                                cx.notify();
                                Some(cx.prompt_for_paths(PathPromptOptions {
                                    files: false,
                                    directories: true,
                                    multiple: false,
                                    prompt: Some(message.into()),
                                }))
                            })
                            .ok()
                            .flatten();
                        if let Some(selection) = selection {
                            let selected = match selection.await {
                                Ok(Ok(Some(mut paths)))
                                    if paths.len() == 1 && !ui_cancel.is_cancelled() =>
                                {
                                    paths.pop()
                                }
                                _ => None,
                            };
                            let _ = answer.try_send(selected);
                        } else {
                            let _ = answer.try_send(None);
                        }
                    }
                    Interaction::Confirm(prompt) => {
                        if this
                            .update(cx, |this, cx| {
                                if this.direct_job_current(token) && !ui_cancel.is_cancelled() {
                                    this.active_page = "cleanup".to_owned();
                                    this.clear_activity_confirm = None;
                                    this.cleanup_execution.status = Some("等待独立确认".to_owned());
                                    this.cleanup_execution.direct.confirmation = Some(prompt);
                                    cx.notify();
                                } else {
                                    let _ = prompt.answer.try_send(false);
                                }
                            })
                            .is_err()
                        {
                            ui_cancel.cancel();
                            receiver.close();
                            break;
                        }
                        // The independent confirmation arrives from a worker,
                        // outside the native pointer/AX dispatch. Publish the
                        // same real frame used by the scan completion path.
                        super::scan_state::publish_scan_finished_frame(window, cx);
                    }
                }
            }
            let output = worker.await;
            if this
                .update(cx, |this, cx| {
                    this.finish_direct_job(token, mutates, output);
                    cx.notify();
                })
                .is_ok()
            {
                super::scan_state::publish_scan_finished_frame(window, cx);
            }
        })
        .detach();
        cx.notify();
    }

    fn finish_direct_job(&mut self, token: Uuid, mutates: bool, output: WorkerOutput) {
        if !self.direct_job_current(token) {
            return;
        }
        self.record_direct_activity(
            ActivityKind::CleanupResult(
                output.audit_outcome,
                self.cleanup_execution
                    .direct
                    .audit_action
                    .unwrap_or("清理相关任务"),
            ),
            output.status.clone(),
        );
        self.cleanup_execution.running = false;
        self.cleanup_execution.cancellation = None;
        self.cleanup_execution.direct.job = None;
        self.cleanup_execution.direct.audit_action = None;
        self.cleanup_execution.direct.audit_operation = None;
        self.cleanup_execution.direct.confirmation = None;
        self.cleanup_execution.direct.opened |= output.opened;
        if let Some(receipt) = output.receipt {
            let id = receipt.operation_id();
            if !self.cleanup_execution.direct.history_ids.contains(&id) {
                self.cleanup_execution.direct.history_ids.push(id);
            }
            self.cleanup_execution.direct.receipt = Some(receipt);
        }
        if let Some(receipt) = output.trash_receipt {
            let id = receipt.operation_id();
            if !self.cleanup_execution.direct.trash_ids.contains(&id) {
                self.cleanup_execution.direct.trash_ids.push(id);
            }
            self.cleanup_execution.direct.trash_receipt = Some(receipt);
        }
        if let Some(ids) = output.trash_ids {
            self.cleanup_execution.direct.trash_ids = ids;
        }
        if let Some(ids) = output.ids {
            self.cleanup_execution.direct.history_ids = ids;
        }
        self.cleanup_execution.direct.review = output.review;
        if mutates {
            // Even an error may follow a successful rename. Do not retain
            // the old scan as an executable report, or auto-retry.
            self.cleanup_execution.rescan_required = true;
            self.usage_snapshot.invalidate();
            self.invalidate_cleanup_review();
        }
        self.cleanup_execution.status = Some(output.status);
    }
}

#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
mod tests {
    use super::*;
    #[test]
    fn live_cleanup_freezes_context_and_stale_completion_cannot_unlock_it() {
        let mut app = DiskloomApp::new();
        let root = PathBuf::from("/fixture/source");
        app.select_root(root.clone());
        let token = Uuid::new_v4();
        let cancel = CancellationToken::new();
        app.cleanup_execution.running = true;
        app.cleanup_execution.direct.job = Some(token);
        app.cleanup_execution.direct.rescan_root = Some(root.clone());
        app.cleanup_execution.cancellation = Some(cancel.clone());
        app.select_root(PathBuf::from("/fixture/other"));
        assert_eq!(app.root_path.as_ref(), Some(&root));
        assert!(!app.can_start_scan());
        assert!(app.begin_cleanup_review().is_none());
        app.finish_direct_job(Uuid::new_v4(), true, WorkerOutput::default());
        assert!(app.cleanup_execution.running);
        app.invalidate_cleanup_review();
        assert!(cancel.is_cancelled());
        app.finish_direct_job(
            token,
            true,
            WorkerOutput {
                status: "fixture worker stopped".into(),
                ..WorkerOutput::default()
            },
        );
        assert!(!app.cleanup_execution.running);
        assert!(app.cleanup_execution.rescan_required);
        assert_eq!(
            app.cleanup_execution.direct.rescan_root.as_ref(),
            Some(&root)
        );
        assert!(!app.cleanup_execution_can_start());
        assert!(app.prepare_scan().is_some());
        assert!(!app.cleanup_execution.rescan_required);
        assert!(app.cleanup_execution.direct.rescan_root.is_none());
    }
    #[test]
    fn audit_uses_live_job_id_and_does_not_infer_success_from_message() {
        use super::super::activity::AuditOutcome;
        let mut app = DiskloomApp::new();
        let job = Uuid::new_v4();
        let op = Uuid::new_v4();
        app.cleanup_execution.running = true;
        app.cleanup_execution.direct.job = Some(job);
        app.cleanup_execution.direct.audit_action = Some("同卷隔离");
        app.cleanup_execution.direct.audit_operation = Some(op);
        app.finish_direct_job(Uuid::new_v4(), true, WorkerOutput::default());
        assert!(app.activity.is_empty());
        app.finish_direct_job(
            job,
            true,
            WorkerOutput {
                status: "fixture uncertain".into(),
                ..WorkerOutput::default()
            },
        );
        let event = app.activity.last().unwrap();
        assert_eq!(
            event.kind,
            ActivityKind::CleanupResult(AuditOutcome::Uncertain, "同卷隔离")
        );
        assert_eq!(event.task, Some(job));
        assert_eq!(event.operation, Some(op));
        assert!(app.cleanup_execution.rescan_required);
        app.clear_activity_history();
        assert!(app.cleanup_execution.rescan_required);
    }
}
