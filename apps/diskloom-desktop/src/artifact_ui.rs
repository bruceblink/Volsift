//! 开发产物目录的大小、来源与统计入口。

use diskloom_core::Finding;
use gpui_kit::component::v_flex;
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::{AnyElement, Context, Div, IntoElement, ParentElement, Styled, div, px};

use super::{
    DiskloomApp,
    overview::format_logical_bytes,
    visual::{muted, warning},
};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use super::{semantic_button::SemanticClick, visual::control_height};

pub(super) fn size_label(bytes: u128, pending: bool, complete: bool) -> String {
    if pending {
        "待统计".to_owned()
    } else if !complete && bytes == 0 {
        "未知（部分统计）".to_owned()
    } else {
        format_logical_bytes(bytes)
    }
}

fn source_label(pending: bool, previous: Option<&str>, scan_time: Option<&str>) -> String {
    if pending {
        previous.unwrap_or("尚无目录大小记录").to_owned()
    } else if let Some(time) = scan_time {
        format!("来源：本次扫描 · {time}")
    } else {
        "来源：本次扫描 · 时间未记录".to_owned()
    }
}

impl DiskloomApp {
    pub(super) fn finding_size_label(finding: &Finding) -> String {
        size_label(
            u128::from(finding.bytes),
            finding.artifact_pending(),
            finding.completeness.is_complete(),
        )
    }

    pub(super) fn artifact_source(&self, index: usize) -> Option<String> {
        if !self.is_artifact_finding(index) {
            return None;
        }
        let finding = self.findings.get(index)?;
        let previous = finding
            .artifact_pending()
            .then(|| self.previous_artifact_size(index))
            .flatten();
        let time = self.artifact_scan_time_label();
        Some(source_label(
            finding.artifact_pending(),
            previous.as_deref(),
            time.as_deref(),
        ))
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn quick_scan_button(&self, cx: &mut Context<Self>) -> Button {
        let enabled = self.can_start_scan();
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let enabled = enabled
            && !self
                .root_path
                .as_deref()
                .is_some_and(|root| self.cargo_temp.matches(root));
        Button::new("overview-quick-scan")
            .accessibility_id("overview-quick-scan")
            .primary()
            .h(control_height(44.0))
            .label("快速检查")
            .disabled(!enabled)
            .semantic_click(
                enabled,
                cx.listener(|this, _, window, cx| {
                    this.start_quick_scan(window, cx);
                }),
            )
    }

    /// 单项统计绑定当前报告版本。重新扫描后旧按钮不能统计新的同序号项目。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn artifact_measure_button(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let finding = self.findings.get(index)?;
        if !finding.artifact_pending() {
            return None;
        }
        let revision = self.artifact_report_token()?;
        let allowed = self.artifact_measurement_allowed();
        let id = format!("artifact-measure-{index}");
        Some(
            Button::new(id.clone())
                .accessibility_id(id)
                .secondary()
                .h(control_height(40.0))
                .label("统计目录大小")
                .accessibility_label(format!(
                    "统计目录大小：{}",
                    super::path_text::PathText::new(&finding.path).text
                ))
                .disabled(!allowed)
                .semantic_click(
                    allowed,
                    cx.listener(move |this, _, window, cx| {
                        if this.artifact_report_token() == Some(revision)
                            && this.artifact_measurement_allowed()
                        {
                            this.start_artifact_measurement(index, window, cx);
                        }
                    }),
                ),
        )
    }

    /// 本范围统计启动新的完整扫描，旧选择不能用于清理。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    pub(super) fn artifact_scope_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if !self.summary_report() {
            return None;
        }
        let revision = self.artifact_report_token()?;
        let allowed = self.can_start_scan();
        Some(
            Button::new("artifact-measure-scope")
                .accessibility_id("artifact-measure-scope")
                .secondary()
                .h(control_height(40.0))
                .label("统计本范围目录大小")
                .disabled(!allowed)
                .semantic_click(
                    allowed,
                    cx.listener(move |this, _, window, cx| {
                        if this.artifact_report_token() == Some(revision) && this.can_start_scan() {
                            this.start_scan(window, cx);
                        }
                    }),
                ),
        )
    }

    /// 快查和单项统计只供浏览。完整扫描后须重新选择并复核。
    pub(super) fn artifact_scope_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.summary_report() {
            return None;
        }
        let panel = scope_panel();
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        let panel = panel.children(self.artifact_scope_button(cx).map(|button| {
            self.overview_reveal
                .button("artifact-measure-scope", button, true, cx)
        }));
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        let _ = cx;
        Some(panel.into_any_element())
    }

    pub(super) fn finding_scope_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.summary_report() {
            return None;
        }
        let panel = scope_panel();
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        let panel = panel.children(self.artifact_scope_button(cx).map(|button| {
            self.findings_reveal
                .button("artifact-measure-scope", button, true, cx)
        }));
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        let _ = cx;
        Some(panel.into_any_element())
    }

    pub(super) fn finding_measure_control(
        &self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        {
            self.artifact_measure_button(index, cx).map(|button| {
                self.findings_reveal
                    .button(&format!("artifact-measure-{index}"), button, true, cx)
                    .into_any_element()
            })
        }
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        {
            let _ = (index, cx);
            None
        }
    }
}

fn scope_panel() -> Div {
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .child(div().text_color(warning()).child("目录汇总仅供浏览"))
        .child(
            div()
                .text_color(muted())
                .whitespace_normal()
                .child("清理前须重新完整扫描，选择项目后再独立复核。重新扫描会清除旧选择。"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_size_is_distinct_from_a_measured_empty_directory() {
        assert_eq!(size_label(0, true, false), "待统计");
        assert_eq!(size_label(0, false, false), "未知（部分统计）");
        assert_ne!(size_label(0, false, true), "待统计");
        assert_ne!(size_label(1024, false, false), "待统计");
    }

    #[test]
    fn historical_values_are_never_presented_as_current() {
        assert_eq!(
            source_label(true, Some("旧记录 · 2026-12-01 · 待核验"), Some("今天")),
            "旧记录 · 2026-12-01 · 待核验"
        );
        assert_eq!(source_label(true, None, Some("今天")), "尚无目录大小记录");
        assert_eq!(
            source_label(false, None, Some("今天")),
            "来源：本次扫描 · 今天"
        );
    }
}
