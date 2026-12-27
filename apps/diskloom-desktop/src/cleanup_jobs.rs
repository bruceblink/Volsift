//! Native cleanup job dispatch and independent confirmation.
use diskloom_cleanup::{
    CancellationToken,
    filesystem::{JournalReport, RestoreRequest},
};
use gpui_kit::{AppContext as _, Context, PathPromptOptions};
use uuid::Uuid;

use super::{
    ActivityKind, DiskloomApp,
    cleanup_direct::{self, Interaction, Job, WorkerOutput},
};

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
impl DiskloomApp {
    pub(super) fn direct_action_available(&self) -> bool {
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        if self.background_blocks_work() || self.cargo_temp.discovering() {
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

    pub(super) fn record_direct_activity(&mut self, kind: ActivityKind, message: String) {
        let state = &self.cleanup_execution.direct;
        let action = state.audit_action.unwrap_or("清理相关任务");
        self.record_activity(
            kind,
            format!("{action} · {message}"),
            state.job,
            state.audit_operation,
        );
    }

    pub(super) fn direct_job_current(&self, job: Uuid) -> bool {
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

    fn admit_direct_job(
        &mut self,
        job: &Job,
    ) -> Option<(std::path::PathBuf, Uuid, bool, bool, CancellationToken)> {
        if !self.direct_action_available() {
            return None;
        }
        let home = self.cleanup_execution.direct.home.clone()?;
        let token = Uuid::new_v4();
        let operation = job.operation();
        let mutates = job.mutates();
        let initialize = !self.cleanup_execution.direct.opened;
        let cancel = CancellationToken::new();
        self.cleanup_execution.running = true;
        self.cleanup_execution.cancellation = Some(cancel.clone());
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
            self.invalidate_artifact_history();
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
        Some((home, token, initialize, mutates, cancel))
    }

    pub(super) fn start_direct_job(
        &mut self,
        job: Job,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        let Some((home, token, initialize, mutates, cancel)) = self.admit_direct_job(&job) else {
            return;
        };
        let window = window.window_handle();
        let worker_cancel = cancel.clone();
        let ui_cancel = cancel;
        let (sender, receiver) = async_channel::bounded(1);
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

    pub(super) fn finish_direct_job(&mut self, token: Uuid, mutates: bool, output: WorkerOutput) {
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
