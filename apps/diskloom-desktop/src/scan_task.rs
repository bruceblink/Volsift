//! Single-root scan worker, bounded event delivery, and finalization.
#![cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]

use std::time::Duration;

use diskloom_core::usage::TreeLimits;
use diskloom_scanner::{ArtifactScan, scan_artifacts_with_tree};
use gpui_kit::{AppContext as _, Context, Window};

use super::{
    DiskloomApp,
    path_text::PathText,
    scan_state::{close_scan_events, publish_scan_finished_frame},
};

impl DiskloomApp {
    /// Start a full read-only scan. Cleanup review still requires a completed report.
    pub(super) fn start_scan(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.start_artifact_scan(ArtifactScan::All, window, cx);
    }

    pub(super) fn start_quick_scan(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.start_artifact_scan(ArtifactScan::Quick, window, cx);
    }

    pub(super) fn start_artifact_measurement(
        &mut self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(finding) = self
            .findings
            .get(index)
            .filter(|finding| finding.artifact_pending())
        else {
            return;
        };
        self.start_artifact_scan(ArtifactScan::One(finding.path.clone()), window, cx);
    }

    fn start_artifact_scan(
        &mut self,
        purpose: ArtifactScan,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let mode = purpose.clone();
        let prepared = if purpose == ArtifactScan::All {
            self.prepare_scan()
        } else {
            self.prepare_artifact_scan(purpose)
        };
        let Some((request, control)) = prepared else {
            return;
        };
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let cargo_temp = self.cargo_temp.matches(&request.roots[0]);
        self.start_scan_clock(cx);
        let token = self.usage_snapshot.token();
        let window = window.window_handle();
        let worker_control = control.clone();
        let ui_control = control.clone();
        let (sender, receiver) = async_channel::bounded(64);
        let worker = cx.background_spawn(async move {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let emit = |event| {
                    if sender.send_blocking(event).is_err() {
                        worker_control.cancel();
                    }
                };
                #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
                let result = if cargo_temp {
                    diskloom_scanner::cargo_temp::scan(&request, &worker_control, emit)
                        .map(|()| None)
                } else {
                    scan_artifacts_with_tree(
                        &request,
                        &worker_control,
                        TreeLimits::default(),
                        &mode,
                        emit,
                    )
                };
                #[cfg(not(all(target_os = "macos", not(feature = "mas-sandbox"))))]
                let result = scan_artifacts_with_tree(
                    &request,
                    &worker_control,
                    TreeLimits::default(),
                    &mode,
                    emit,
                );
                result.map_err(|error| match error {
                    diskloom_scanner::ScanError::RootNotDirectory(path) => {
                        format!("扫描根目录不是目录：{}", PathText::new(&path).text)
                    }
                    diskloom_scanner::ScanError::EmptyRoots => error.to_string(),
                    #[cfg(target_os = "macos")]
                    diskloom_scanner::ScanError::InvalidCargoTempRoot => error.to_string(),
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
                // Yield between batches so cancellation and rendering can run.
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
}
