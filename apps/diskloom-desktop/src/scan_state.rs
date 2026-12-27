//! 桌面扫描任务状态、定时更新与事件接收。

use std::time::Duration;

use diskloom_core::{IncompleteReason, ScanEvent};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_core::{
    ScanRequest,
    usage::{DiskUsageTree, TreeLimits},
};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_scanner::{ScanControl, scan_with_tree};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use gpui_kit::AppContext as _;
use gpui_kit::{AnyWindowHandle, AsyncApp, Context, Window};

use super::{DiskloomApp, completion_status, path_text, timing::ScanTiming, volume_for_path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanTerminal {
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FrozenLimits {
    pub(super) max_depth: usize,
    pub(super) max_entries: usize,
    pub(super) include_hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanPhase {
    AwaitingDirectory,
    ChoosingDirectory,
    Ready,
    Starting,
    Reading,
    Cancelling,
    Draining,
    Completed,
    Partial,
    Cancelled,
    Failed,
}

impl ScanPhase {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::AwaitingDirectory => "等待可用扫描目录",
            Self::ChoosingDirectory => "等待目录选择",
            Self::Ready => "等待手动开始",
            Self::Starting => "正在准备扫描",
            Self::Reading => "正在读取与统计目录",
            Self::Cancelling => "正在取消",
            Self::Draining => "正在等待任务退出",
            Self::Completed => "扫描完成",
            Self::Partial => "部分完成",
            Self::Cancelled => "扫描已取消",
            Self::Failed => "扫描失败",
        }
    }

    pub(super) fn explanation(self) -> &'static str {
        match self {
            Self::AwaitingDirectory => "请先选择可用目录；沙箱模式需要有效授权。",
            Self::ChoosingDirectory => "取消目录选择会保留先前的扫描报告。",
            Self::Ready => "仅在手动启动后读取所选目录，不自动扫描。",
            Self::Starting => "等待后台任务验证目录与访问权限，尚未收到扫描开始事件。",
            Self::Reading => "正在枚举目录、匹配规则和统计候选。总工作量未知。",
            Self::Cancelling => "已请求停止。阻塞的系统 I/O 可能仍需返回，已收到的结果继续保留。",
            Self::Draining => "已收到扫描器结束事件。等待后台任务退出及访问租约释放。",
            Self::Completed => "任务已退出，报告在约定范围内完整。不代表可安全删除。",
            Self::Partial => "任务已退出，但存在统计限制或读取问题。请检查完整性和警告。",
            Self::Cancelled => "任务已退出，保留本次已收到的结果；只有手动操作才会重新扫描。",
            Self::Failed => {
                "本次任务未正常完成。检查目录、授权和错误说明后，可手动重试或选择其他目录。"
            }
        }
    }

    pub(super) fn is_problem(self) -> bool {
        matches!(
            self,
            Self::Cancelling | Self::Partial | Self::Cancelled | Self::Failed
        )
    }
}

// Close event delivery explicitly after the scanner returns, even if an
// executor retains its completed future or an extra sender. Buffered events
// remain readable. The consumer still awaits the worker before finalizing.
pub(super) fn close_scan_events<T, R>(sender: async_channel::Sender<T>, result: R) -> R {
    sender.close();
    drop(sender);
    result
}

// Publish the actual final frame, not a fabricated accessibility snapshot.
// Run after the entity update has returned, through the same window that
// initiated the scan. This covers background completion outside pointer/AX
// dispatch; ordinary frame scheduling remains responsible for presentation.
pub(super) fn publish_scan_finished_frame(window: AnyWindowHandle, cx: &mut AsyncApp) {
    let _ = window.update(cx, |_, window, cx| {
        window.defer(cx, |window, _cx| {
            #[cfg(target_os = "macos")]
            super::semantic_button::refresh_native_frame(window, _cx);
            #[cfg(not(target_os = "macos"))]
            window.refresh();
            #[cfg(feature = "ui-acceptance")]
            if super::semantic_button::trace_enabled() {
                eprintln!(
                    "P1_S4_SCAN_COMPLETION stage=frame_refreshed window_active={}",
                    window.is_window_active()
                );
            }
        });
    });
}

impl DiskloomApp {
    pub(super) fn scan_phase(&self) -> ScanPhase {
        if self.scanning {
            if self.scan_terminal.is_some() {
                ScanPhase::Draining
            } else if self.cancel_requested {
                ScanPhase::Cancelling
            } else if self.scan_started {
                ScanPhase::Reading
            } else {
                ScanPhase::Starting
            }
        } else if self.choosing_directory {
            ScanPhase::ChoosingDirectory
        } else if self.scan_failed {
            ScanPhase::Failed
        } else if self.scan_terminal == Some(ScanTerminal::Cancelled) {
            ScanPhase::Cancelled
        } else if let Some(completeness) = &self.scan_completeness {
            if completeness.is_complete() {
                ScanPhase::Completed
            } else {
                ScanPhase::Partial
            }
        } else if self.can_start_scan() {
            ScanPhase::Ready
        } else {
            ScanPhase::AwaitingDirectory
        }
    }

    pub(super) fn can_request_cancel(&self) -> bool {
        self.scanning && !self.cancel_requested && self.scan_terminal.is_none()
    }

    pub(super) fn scan_start_label(&self) -> &'static str {
        if self.scanning {
            "正在扫描…"
        } else if self.scan_terminal.is_some() || self.scan_failed {
            "重新只读扫描"
        } else {
            "开始只读扫描"
        }
    }

    pub(super) fn scan_cancel_label(&self) -> &'static str {
        if self.scanning && self.scan_terminal.is_some() {
            "等待任务退出…"
        } else if self.cancel_requested {
            "正在取消…"
        } else {
            "取消扫描"
        }
    }

    pub(super) fn begin_scan_task(&mut self, max_depth: usize, max_entries: usize) {
        self.frozen_limits = Some(FrozenLimits {
            max_depth,
            max_entries,
            include_hidden: self.include_hidden,
        });
        self.scan_timing = Some(ScanTiming::start());
        self.scan_activity_id = Some(uuid::Uuid::new_v4());
    }

    pub(super) fn scan_limits_label(&self) -> String {
        if let Some(limits) = self.frozen_limits {
            format!(
                "本次上限：目录深度 {} · 目录项 {}（不是预计总量） · {}",
                limits.max_depth,
                limits.max_entries,
                super::settings::hidden_label(limits.include_hidden)
            )
        } else if self.acceptance_fixture {
            "合成报告 · 无真实任务资源上限".to_owned()
        } else {
            format!(
                "下次上限：目录深度 {} · 目录项 {} · {}",
                self.scan_depth,
                self.scan_entry_limit,
                super::settings::hidden_label(self.include_hidden)
            )
        }
    }

    pub(super) fn fail_scan(&mut self, message: String) {
        self.usage_snapshot.invalidate();
        self.invalidate_cleanup_review();
        // A worker error supersedes any earlier terminal event. Keep received
        // findings for inspection, but do not present a successful report.
        self.scan_failed = true;
        self.scan_completeness = None;
        self.status = message;
        let detail = format!(
            "{} · 已检查 {} 项 · 候选 {} 项 · 警告 {} 条 · 根目录：{}\n{}",
            self.status,
            self.entries,
            self.findings.len(),
            self.warnings,
            self.root_label(),
            self.scan_timing_labels().join("\n")
        );
        let task = self.scan_activity_id.take();
        self.record_activity(super::ActivityKind::ScanFailed, detail, task, None);
    }

    pub(super) fn finish_scan_timing(&mut self) {
        if let Some(timing) = self.scan_timing.as_mut() {
            timing.finish();
        }
    }

    pub(super) fn scan_timing_labels(&self) -> Vec<String> {
        self.scan_timing
            .as_ref()
            .map(ScanTiming::labels)
            .unwrap_or_else(|| {
                vec![if self.acceptance_fixture {
                    "合成报告 · 无实际扫描时间".to_owned()
                } else {
                    "尚未记录扫描任务时间".to_owned()
                }]
            })
    }

    // Weak entity updates end when the worker completes, the report changes,
    // or the window drops. The timer only repaints; it never starts a scan.
    pub(super) fn start_scan_clock(&self, cx: &mut Context<Self>) {
        let Some(token) = self.scan_timing.as_ref().map(ScanTiming::token) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let running = this
                    .update(cx, |this, cx| {
                        let current = this.scanning
                            && this.scan_timing.as_ref().is_some_and(|timing| {
                                timing.is_running() && timing.token() == token
                            });
                        if current {
                            cx.notify();
                        }
                        current
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
        })
        .detach();
    }

    /// 在启动后台任务前一次性冻结扫描范围和限制。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn prepare_scan(&mut self) -> Option<(ScanRequest, ScanControl)> {
        if !self.can_start_scan() {
            return None;
        }
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        self.invalidate_background_scan();
        let mut request = ScanRequest::new(vec![self.root_path.clone()?]);
        request.max_depth = self.scan_depth;
        request.max_entries = self.scan_entry_limit;
        request.include_hidden = self.include_hidden;
        self.reset_report();
        self.status = "正在准备扫描".to_owned();
        self.scanning = true;
        self.begin_scan_task(request.max_depth, request.max_entries);
        let control = ScanControl::new();
        self.scan_control = Some(control.clone());
        self.record_scan_activity(
            super::ActivityKind::ScanAdmitted,
            format!(
                "扫描任务已受理 · {} · {}",
                self.root_label(),
                self.scan_limits_label()
            ),
        );
        Some((request, control))
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn finish_scan(&mut self, result: Result<(), String>) {
        self.finish_scan_timing();
        self.scanning = false;
        self.scan_control = None;
        self.cancel_requested = false;
        match result {
            Err(error) => self.fail_scan(format!("扫描失败：{error}")),
            Ok(()) if self.scan_terminal.is_none() => {
                self.fail_scan("扫描失败：后台任务没有返回终止事件".to_owned())
            }
            Ok(()) => self.record_scan_exit(),
        }
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn finish_scan_with_tree(
        &mut self,
        token: Option<u64>,
        result: Result<Option<DiskUsageTree>, String>,
    ) {
        if self.usage_snapshot.token() != token || !self.scanning {
            return;
        }
        match result {
            Ok(tree) => {
                self.finish_scan(Ok(()));
                if !self.scan_failed
                    && let (Some(report_version), Some(tree)) = (token, tree)
                {
                    self.usage_snapshot.commit(
                        super::UsageSnapshot {
                            report_version,
                            tree: tree.into(),
                        },
                        self.root_path.as_deref(),
                    );
                }
            }
            Err(error) => self.finish_scan(Err(error)),
        }
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn start_scan(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((request, control)) = self.prepare_scan() else {
            return;
        };
        self.start_scan_clock(cx);
        let token = self.usage_snapshot.token();
        let window = window.window_handle();
        let worker_control = control.clone();
        let ui_control = control.clone();
        let (sender, receiver) = async_channel::bounded(64);
        let worker = cx.background_spawn(async move {
            // A Rust unwind must not leave the desktop permanently busy.
            // This does not catch process aborts or forcibly interrupt I/O.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scan_with_tree(&request, &worker_control, TreeLimits::default(), |event| {
                    if sender.send_blocking(event).is_err() {
                        worker_control.cancel();
                    }
                })
                .map_err(|error| match error {
                    diskloom_scanner::ScanError::RootNotDirectory(path) => format!(
                        "扫描根目录不是目录：{}",
                        path_text::PathText::new(&path).text
                    ),
                    diskloom_scanner::ScanError::EmptyRoots => error.to_string(),
                })
            }))
            .unwrap_or_else(|_| Err("扫描后台任务异常退出".to_owned()));
            #[cfg(feature = "ui-acceptance")]
            if super::semantic_button::trace_enabled() {
                eprintln!("P1_S4_SCAN_COMPLETION stage=worker_returned");
            }
            close_scan_events(sender, result)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let mut events = vec![event];
                while events.len() < 64 {
                    match receiver.try_recv() {
                        Ok(event) => events.push(event),
                        Err(_) => break,
                    }
                }
                if this
                    .update(cx, |this, cx| {
                        if this.usage_snapshot.token() == token {
                            for event in events {
                                this.apply_event(event);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    ui_control.cancel();
                    receiver.close();
                    break;
                }
                // recv() 在通道非空时不会让出。每批显式让出，确保绘制和取消输入可运行。
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
            }
            #[cfg(feature = "ui-acceptance")]
            if super::semantic_button::trace_enabled() {
                eprintln!("P1_S4_SCAN_COMPLETION stage=events_drained");
            }
            let result = worker.await;
            let finalized = this
                .update(cx, |this, cx| {
                    let was_scanning = this.scanning;
                    this.finish_scan_with_tree(token, result);
                    cx.notify();
                    was_scanning && !this.scanning
                })
                .unwrap_or(false);
            if finalized {
                #[cfg(feature = "ui-acceptance")]
                if super::semantic_button::trace_enabled() {
                    eprintln!("P1_S4_SCAN_COMPLETION stage=state_finalized");
                }
                publish_scan_finished_frame(window, cx);
            }
        })
        .detach();
        cx.notify();
    }

    /// 请求当前扫描停止，并保留扫描器已经发送的结果。
    pub(super) fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        if self.request_cancel() {
            cx.notify();
        }
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn request_cancel(&mut self) -> bool {
        if !self.can_request_cancel() {
            return false;
        }
        if let Some(control) = &self.scan_control {
            control.cancel();
            self.cancel_requested = true;
            self.status = "正在取消扫描".to_owned();
            self.record_scan_activity(
                super::ActivityKind::ScanCancelRequested,
                "用户请求取消扫描；等待后台退出".to_owned(),
            );
            return true;
        }
        false
    }

    pub(super) fn apply_event(&mut self, event: ScanEvent) {
        // For this single-root task, terminal events are final. The consumer
        // drains its channel before releasing admission. No late progress,
        // finding or warning can overwrite a completed or failed report.
        if self.scan_terminal.is_some() || self.scan_failed {
            return;
        }
        self.invalidate_cleanup_review();
        match event {
            ScanEvent::Started { root } => {
                self.selected_volume = volume_for_path(&self.volumes, &root);
                self.root_path = Some(root);
                self.scan_started = true;
                if !self.cancel_requested {
                    self.status = "正在读取与统计目录".to_owned();
                }
                self.record_scan_activity(
                    super::ActivityKind::ScanReading,
                    format!("开始扫描 · {}", self.root_label()),
                );
            }
            ScanEvent::Progress { entries, findings } => {
                self.entries = entries;
                if !self.cancel_requested {
                    self.status =
                        format!("正在扫描，已检查 {entries} 项，发现 {findings} 个候选目录");
                }
            }
            ScanEvent::Finding(finding) => {
                self.findings.push(finding);
                self.selected_finding.get_or_insert(0);
                if !self.cancel_requested {
                    self.status = format!("正在扫描，已发现 {} 个候选目录", self.findings.len());
                }
            }
            ScanEvent::Warning { path, message } => {
                self.warnings = self.warnings.saturating_add(1);
                let warning = format!("{} · {}", path_text::PathText::new(&path).text, message);
                self.warning_log.push(warning.clone());
                if self.warning_log.len() > 24 {
                    self.warning_log.remove(0);
                }
                self.record_scan_activity(
                    super::ActivityKind::Warning,
                    format!("路径警告 · {warning}"),
                );
            }
            ScanEvent::Completed {
                entries,
                findings,
                completeness,
            } => {
                self.entries = entries;
                self.scan_terminal = Some(ScanTerminal::Completed);
                self.status = completion_status("扫描完成", findings, &completeness);
                self.scan_completeness = Some(completeness);
            }
            ScanEvent::Cancelled {
                entries,
                findings,
                completeness,
            } => {
                self.entries = entries;
                self.scan_terminal = Some(ScanTerminal::Cancelled);
                let mut completeness = completeness;
                completeness.mark(IncompleteReason::Cancelled);
                self.status = completion_status("扫描已取消，保留", findings, &completeness);
                self.scan_completeness = Some(completeness);
            }
        }
    }
}

#[cfg(test)]
mod event_stream_tests {
    use super::close_scan_events;

    #[test]
    fn explicit_close_preserves_order_and_eof_with_a_retained_sender() {
        let (sender, receiver) = async_channel::bounded(2);
        let retained = sender.clone();
        sender.try_send(10).unwrap();
        sender.try_send(20).unwrap();
        assert_eq!(close_scan_events(sender, "worker result"), "worker result");
        assert_eq!(receiver.try_recv().unwrap(), 10);
        assert_eq!(receiver.try_recv().unwrap(), 20);
        assert!(matches!(
            receiver.try_recv(),
            Err(async_channel::TryRecvError::Closed)
        ));
        assert!(retained.try_send(30).is_err());
    }
}
