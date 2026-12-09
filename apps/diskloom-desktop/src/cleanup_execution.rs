//! 清理执行状态与桌面后台任务入口。

#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use std::{env, path::PathBuf};

#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_cleanup::FileReceiptStore;
use diskloom_cleanup::{CancellationToken, OperationReceipt};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_cleanup::{CleanupError, CleanupExecutor, CleanupTarget, WriteGrant};
use diskloom_core::cleanup::CleanupDestination;
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use gpui_kit::AppContext as _;
use gpui_kit::Context;
use uuid::Uuid;

use super::DiskloomApp;

/// 当前会话的清理执行结果。收据保留逐项成功、失败和恢复状态。
pub(super) struct CleanupExecution {
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) store: FileReceiptStore,
    pub(super) running: bool,
    pub(super) cancellation: Option<CancellationToken>,
    pub(super) operation_id: Option<Uuid>,
    pub(super) receipt: Option<OperationReceipt>,
    pub(super) moved: usize,
    pub(super) failed: usize,
    pub(super) cancelled: bool,
    pub(super) rescan_required: bool,
    pub(super) status: Option<String>,
}

impl CleanupExecution {
    pub(super) fn new() -> Self {
        Self {
            #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
            store: FileReceiptStore::new(receipt_directory()),
            running: false,
            cancellation: None,
            operation_id: None,
            receipt: None,
            moved: 0,
            failed: 0,
            cancelled: false,
            rescan_required: false,
            status: None,
        }
    }

    pub(super) fn clear_for_new_report(&mut self) {
        if self.running {
            return;
        }
        self.operation_id = None;
        self.receipt = None;
        self.moved = 0;
        self.failed = 0;
        self.cancelled = false;
        self.rescan_required = false;
        self.status = None;
    }

    pub(super) fn status_label(&self) -> Option<String> {
        if self.running {
            Some("正在执行清理，已处理结果会逐项保存".to_owned())
        } else {
            self.status.clone()
        }
    }
}

impl DiskloomApp {
    pub(super) fn cleanup_execution_can_start(&self) -> bool {
        !self.acceptance_fixture
            && !self.cleanup_execution.running
            && self.cleanup_review.confirmed
            && self.cleanup_plan_is_current()
            && matches!(
                self.cleanup_review.destination,
                CleanupDestination::SystemTrash
            )
    }

    pub(super) fn cleanup_execution_is_active(&self) -> bool {
        self.cleanup_execution.running
    }

    pub(super) fn begin_cleanup_execution(&mut self, _cx: &mut Context<Self>) {
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        {
            self.cleanup_execution.status =
                Some("当前沙箱模式还没有接入显式写授权适配器".to_owned());
            self.record_activity("清理执行未启动 · 当前沙箱模式缺少写授权".to_owned());
        }

        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        self.begin_cleanup_execution_local(_cx);
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn begin_cleanup_execution_local(&mut self, cx: &mut Context<Self>) {
        if !self.cleanup_execution_can_start() {
            return;
        }
        let Some(plan) = self.cleanup_review.plan.clone() else {
            return;
        };
        let grant = match WriteGrant::confirm(plan.root().to_owned()) {
            Ok(grant) => grant,
            Err(error) => {
                self.set_cleanup_execution_error(error);
                return;
            }
        };
        let target = match plan.destination() {
            CleanupDestination::SystemTrash => CleanupTarget::SystemTrash,
            CleanupDestination::Quarantine => {
                self.cleanup_execution.status = Some("隔离区需要在执行阶段单独选择".to_owned());
                return;
            }
        };
        let confirmed = match CleanupExecutor::confirm(&plan, grant, target) {
            Ok(confirmed) => confirmed,
            Err(error) => {
                self.set_cleanup_execution_error(error);
                return;
            }
        };
        let operation_id = confirmed.operation_id();
        let cancellation = CancellationToken::new();
        let worker_store = self.cleanup_execution.store.clone();
        let worker_cancellation = cancellation.clone();
        let worker = cx.background_spawn(async move {
            CleanupExecutor::execute(confirmed, &worker_store, &worker_cancellation)
        });
        self.cleanup_execution.running = true;
        self.cleanup_execution.cancellation = Some(cancellation);
        self.cleanup_execution.operation_id = Some(operation_id);
        self.cleanup_execution.status = None;
        self.record_activity(format!("清理执行已启动 · 操作 {operation_id}"));
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_cleanup_execution(operation_id, result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn finish_cleanup_execution(
        &mut self,
        operation_id: Uuid,
        result: Result<diskloom_cleanup::ExecutionReport, CleanupError>,
    ) {
        if self.cleanup_execution.operation_id != Some(operation_id) {
            return;
        }
        self.cleanup_execution.running = false;
        self.cleanup_execution.cancellation = None;
        match result {
            Ok(report) => {
                let moved = report.moved;
                let failed = report.failed;
                let cancelled = report.cancelled;
                let receipt = report.into_receipt();
                self.cleanup_execution.receipt = Some(receipt);
                self.cleanup_execution.moved = moved;
                self.cleanup_execution.failed = failed;
                self.cleanup_execution.cancelled = cancelled;
                self.cleanup_execution.rescan_required = moved > 0;
                self.cleanup_execution.status = Some(execution_status(moved, failed, cancelled));
                self.invalidate_cleanup_review();
                self.record_activity(self.cleanup_execution.status.clone().unwrap_or_default());
            }
            Err(error) => self.set_cleanup_execution_error(error),
        }
    }

    pub(super) fn cancel_cleanup_execution(&mut self) {
        if let Some(cancellation) = &self.cleanup_execution.cancellation {
            cancellation.cancel();
            self.cleanup_execution.status = Some("正在取消清理，已完成条目保留在收据中".to_owned());
            self.record_activity("用户请求取消清理".to_owned());
        }
    }

    pub(super) fn request_cleanup_rescan(
        &mut self,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        if self.cleanup_execution.running || !self.cleanup_execution.rescan_required {
            return;
        }
        self.cleanup_execution.rescan_required = false;
        self.record_activity("清理完成，开始重新扫描".to_owned());
        self.request_cleanup_rescan_platform(window, cx);
        cx.notify();
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn request_cleanup_rescan_platform(
        &mut self,
        window: &gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        self.start_scan(window, cx);
    }

    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    fn request_cleanup_rescan_platform(
        &mut self,
        _window: &gpui_kit::Window,
        _cx: &mut Context<Self>,
    ) {
        self.cleanup_execution.status = Some("请在当前目录授权可用后重新扫描".to_owned());
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn set_cleanup_execution_error(&mut self, error: CleanupError) {
        let message = format!("清理未执行：{error}");
        self.cleanup_execution.running = false;
        self.cleanup_execution.cancellation = None;
        self.cleanup_execution.status = Some(message.clone());
        self.record_activity(message);
    }
}

#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
fn execution_status(moved: usize, failed: usize, cancelled: bool) -> String {
    if cancelled {
        return format!("清理已取消 · 已移动 {moved} 项 · 失败 {failed} 项 · 可从活动收据恢复");
    }
    if failed == 0 {
        return format!("清理完成 · 已移动 {moved} 项 · 需要重新扫描");
    }
    format!("清理部分完成 · 已移动 {moved} 项 · 失败 {failed} 项 · 请查看活动收据")
}

#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
fn receipt_directory() -> PathBuf {
    if let Some(path) = env::var_os("DISKLOOM_RECEIPT_DIR") {
        return PathBuf::from(path);
    }
    if let Some(path) = env::var_os("XDG_STATE_HOME") {
        return PathBuf::from(path).join("diskloom/cleanup");
    }
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home).join(".local/state/diskloom/cleanup");
    }
    PathBuf::from(".diskloom/cleanup")
}
