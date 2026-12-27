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
    super::cleanup_direct::{self, Confirmation, Job},
    diskloom_cleanup::{
        access::CleanupRequest,
        filesystem::{JournalReport, MAX_DIRECT_CLEANUP_ITEMS, RecoveryReview, SystemTrashReport},
    },
    diskloom_core::cleanup::CleanupDestination,
    std::path::PathBuf,
};

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
pub(super) struct DirectUi {
    pub(super) home: Option<PathBuf>,
    pub(super) opened: bool,
    pub(super) rescan_root: Option<PathBuf>,
    pub(super) job: Option<Uuid>,
    pub(super) audit_action: Option<&'static str>,
    pub(super) audit_operation: Option<Uuid>,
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
    test,
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
mod tests {
    use super::super::cleanup_direct::WorkerOutput;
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
