//! 发现项的多行展示；路径与完整性在各页面使用同一语义。

use diskloom_core::Finding;
use gpui_kit::base::SelectableText;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, IntoElement, ParentElement, Styled, div, px,
};

use super::{
    DiskloomApp, border, brand_cyan, category_label, completeness_label, confidence_label,
    format_bytes, muted, success, surface_raised, warning,
};

/// 保留完整文字，允许按可用宽度折行和选择复制。
pub(super) fn selectable_text(id: String, text: String) -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .whitespace_normal()
        .child(SelectableText::new(id, text))
}

/// 独立操作按钮避免长路径被单行按钮标签截断。
pub(super) fn copy_path_button(id: String, finding: &Finding) -> Button {
    let path = finding.path.display().to_string();
    Button::new(id)
        .ghost()
        .h(px(40.0))
        .label("复制完整路径")
        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.clone())))
}

/// 一张候选目录卡片，明确区分逻辑长度、完整性与处理方式。
pub(super) fn finding_card(finding: &Finding, prefix: &str, index: usize, selected: bool) -> Div {
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .p(px(16.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(if selected { brand_cyan() } else { border() })
        .bg(surface_raised())
        .child(
            h_flex()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    div()
                        .text_color(brand_cyan())
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(category_label(finding.category)),
                )
                .child(div().text_color(muted()).child(finding.rule_id.clone()))
                .child(
                    div()
                        .text_color(muted())
                        .child(format!("可信度 {}", confidence_label(finding.confidence))),
                ),
        )
        .child(selectable_text(
            format!("{prefix}-path-{index}"),
            finding.path.display().to_string(),
        ))
        .child(div().whitespace_normal().child(format!(
            "逻辑长度 {} · {} 字节 · {} 项",
            format_bytes(finding.bytes),
            finding.bytes,
            finding.item_count
        )))
        .child(
            div()
                .whitespace_normal()
                .text_color(if finding.completeness.is_complete() {
                    success()
                } else {
                    warning()
                })
                .child(completeness_label(&finding.completeness)),
        )
        .child(
            div()
                .whitespace_normal()
                .text_color(muted())
                .child(finding.reason.clone()),
        )
        .child(div().text_color(success()).child("仅报告 · 不执行清理"))
}

impl DiskloomApp {
    /// 概览只呈现少量重点发现，完整列表通过明确入口打开。
    pub(crate) fn finding_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex().w_full().min_w(px(0.0)).gap(px(12.0)).child(
            h_flex()
                .flex_wrap()
                .gap(px(12.0))
                .child(div().flex_1().text_lg().child("重点发现"))
                .child(
                    Button::new("open-all-findings")
                        .ghost()
                        .label(format!("查看全部 {} 项", self.findings.len()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.active_page = "findings".to_owned();
                            cx.notify();
                        })),
                ),
        );
        if self.findings.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .bg(surface_raised())
                    .whitespace_normal()
                    .text_color(muted())
                    .child(self.empty_findings_message()),
            );
        } else {
            list = list.children(
                self.findings
                    .iter()
                    .take(6)
                    .enumerate()
                    .map(|(index, finding)| finding_card(finding, "overview", index, false)),
            );
            if self.findings.len() > 6 {
                list = list.child(
                    div()
                        .text_color(muted())
                        .child("此处展示前 6 项，其余结果可在发现项页面查看。"),
                );
            }
        }
        list.into_any_element()
    }
}
