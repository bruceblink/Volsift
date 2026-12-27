//! Directory selection and scan setting controls.
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use super::scan_state;
use super::{Context, DiskloomApp};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use gpui_kit::PathPromptOptions;

impl DiskloomApp {
    /// 打开平台目录选择器，并把用户选择的目录设为下一次扫描范围。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn choose_directory(&mut self, cx: &mut Context<Self>) {
        if !self.can_choose_directory() {
            return;
        }
        self.invalidate_cleanup_review();
        self.choosing_directory = true;
        let window = cx.active_window();
        cx.notify();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择扫描目录".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            if this
                .update(cx, |this, cx| {
                    this.choosing_directory = false;
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                // 路径保留原始字节，目录有效性由后台扫描器检查。
                                this.select_root(path);
                            }
                        }
                        Ok(Err(error)) => this.status = format!("目录选择失败：{error}"),
                        Err(_) => this.status = "目录选择器已关闭，请重新选择目录".to_owned(),
                        Ok(Ok(None)) => {}
                    }
                    cx.notify();
                })
                .is_ok()
                && let Some(window) = window
            {
                scan_state::publish_scan_finished_frame(window, cx);
            }
        })
        .detach();
    }

    /// 卷选择仅查看容量，不改变用户通过目录选择器确定的扫描范围。
    pub(super) fn can_cycle_volume(&self) -> bool {
        self.can_choose_directory() && !self.volume_loading && !self.volumes.is_empty()
    }

    pub(super) fn cycle_volume(&mut self, cx: &mut Context<Self>) {
        if !self.can_cycle_volume() {
            return;
        }
        let next = self
            .selected_volume
            .map_or(0, |index| (index + 1) % self.volumes.len());
        self.selected_volume = Some(next);
        cx.notify();
    }

    /// 调整扫描深度，下一次扫描使用新的有界参数。
    pub(super) fn adjust_scan_depth(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.settings_editable() {
            return;
        }
        let next = (self.scan_depth as isize + delta).clamp(1, 64) as usize;
        if self.scan_depth != next {
            self.invalidate_artifact_history();
        }
        self.scan_depth = next;
        cx.notify();
    }

    /// 调整目录项预算，避免扫描任务使用无界资源。
    pub(super) fn adjust_entry_limit(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.settings_editable() {
            return;
        }
        let next = (self.scan_entry_limit as isize + delta).clamp(10_000, 1_000_000) as usize;
        if self.scan_entry_limit != next {
            self.invalidate_artifact_history();
        }
        self.scan_entry_limit = next;
        cx.notify();
    }
}
