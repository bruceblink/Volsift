//! 概览页中的发现项列表组件。

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div, px};

use super::{
    DiskloomApp, border, brand_cyan, category_label, confidence_label, muted, success,
    surface_raised,
};

impl DiskloomApp {
    pub(crate) fn finding_list(&self) -> AnyElement {
        let rows = self
            .findings
            .iter()
            .map(|finding| {
                v_flex()
                    .gap(px(5.0))
                    .p(px(14.0))
                    .border_1()
                    .border_color(border())
                    .bg(surface_raised())
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_color(brand_cyan())
                                    .child(category_label(finding.category)),
                            )
                            .child(div().child(format!("· {}", finding.rule_id)))
                            .child(div().flex_1())
                            .child(div().text_color(success()).child(format!(
                                "可信度 {} · 仅报告",
                                confidence_label(finding.confidence)
                            ))),
                    )
                    .child(div().child(finding.path.display().to_string()))
                    .child(div().text_color(muted()).child(format!(
                        "{} 字节 · {} 项 · {}",
                        finding.bytes, finding.item_count, finding.reason
                    )))
            })
            .collect::<Vec<_>>();
        v_flex()
            .gap(px(8.0))
            .children(if rows.is_empty() {
                vec![
                    div()
                        .p(px(14.0))
                        .bg(surface_raised())
                        .child("扫描后将在这里显示候选目录"),
                ]
            } else {
                rows
            })
            .into_any_element()
    }
}
