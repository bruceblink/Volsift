//! 发现项的多行展示；路径与完整性在各页面使用同一语义。

use std::path::Path;

use diskloom_core::Finding;
use gpui_kit::assets::IconName;
use gpui_kit::base::SelectableText;
use gpui_kit::component::{
    Icon,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, IntoElement, ParentElement, Styled, div, px,
};

use super::path_text::PathText;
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
    let (item, label) = path_clipboard_item(&finding.path);
    Button::new(id)
        .ghost()
        .h(px(40.0))
        .label(label)
        .on_click(move |_, _, cx| cx.write_to_clipboard(item.clone()))
}

fn path_clipboard_item(path: &Path) -> (ClipboardItem, &'static str) {
    let path = PathText::new(path);
    let label = path.copy_label();
    (ClipboardItem::new_string(path.text), label)
}

/// 一张候选目录卡片，明确区分逻辑长度、完整性与处理方式。
pub(super) fn finding_card(finding: &Finding, prefix: &str, index: usize, selected: bool) -> Div {
    let path = PathText::new(&finding.path);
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
        .child(selectable_text(format!("{prefix}-path-{index}"), path.text))
        .children(path.encoded.then(|| {
            div()
                .whitespace_normal()
                .text_color(muted())
                .child("此路径使用无损十六进制编码，需解码后使用。")
        }))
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
    pub(crate) fn finding_list(&self, top_indices: &[usize], cx: &mut Context<Self>) -> AnyElement {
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
                            this.reset_findings_browser();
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
                top_indices
                    .iter()
                    .filter_map(|&index| self.findings.get(index).map(|finding| (index, finding)))
                    .map(|(index, finding)| {
                        let path = PathText::new(&finding.path);
                        let name = finding
                            .path
                            .file_name()
                            .map(|name| PathText::new(Path::new(name)).text)
                            .unwrap_or_else(|| path.text.clone());
                        v_flex()
                            .w_full()
                            .min_w(px(0.0))
                            .gap(px(4.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(border())
                            .bg(surface_raised())
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w(px(0.0))
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(Icon::new(IconName::Folder).text_color(brand_cyan()))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .whitespace_normal()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .whitespace_normal()
                                            .child(format_bytes(finding.bytes)),
                                    )
                                    .child(div().text_color(muted()).whitespace_normal().child(
                                        format!("可信度 {}", confidence_label(finding.confidence)),
                                    ))
                                    .child(
                                        Button::new(format!("overview-detail-{index}"))
                                            .ghost()
                                            .h(px(40.0))
                                            .label("查看详情")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_finding_detail(index, window, cx)
                                            })),
                                    ),
                            )
                            .child(selectable_text(format!("overview-path-{index}"), path.text))
                            .child(
                                div()
                                    .text_color(muted())
                                    .text_sm()
                                    .whitespace_normal()
                                    .child(format!(
                                        "{} · {} · {}",
                                        category_label(finding.category),
                                        finding.rule_id,
                                        completeness_label(&finding.completeness)
                                    )),
                            )
                            .children(path.encoded.then(|| {
                                div()
                                    .text_color(muted())
                                    .whitespace_normal()
                                    .child("无损编码路径")
                            }))
                    }),
            );
            if self.findings.len() > 6 {
                list = list.child(
                    div()
                        .text_color(muted())
                        .child("按逻辑长度降序展示前 6 项，其余结果可在发现项页面查看。"),
                );
            }
        }
        list.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_keeps_unicode_path_and_label() {
        let original = "/tmp/研究/🦀/真实�";
        let (item, label) = path_clipboard_item(Path::new(original));
        assert_eq!(item.text().as_deref(), Some(original));
        assert_eq!(label, "复制完整路径");
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_copies_lossless_unix_representation_and_label() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

        let path = Path::new(OsStr::from_bytes(b"/tmp/\xff"));
        let (item, label) = path_clipboard_item(path);
        assert_eq!(item.text().as_deref(), Some("unix-bytes-hex:2f746d702fff"));
        assert_eq!(label, "复制无损编码路径");
    }

    #[cfg(windows)]
    #[test]
    fn clipboard_copies_lossless_windows_representation_and_label() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt as _};

        let path = OsString::from_wide(&[0x0043, 0x003a, 0x005c, 0xd800]);
        let (item, label) = path_clipboard_item(Path::new(&path));
        assert_eq!(
            item.text().as_deref(),
            Some("windows-utf16-hex:0043003a005cd800")
        );
        assert_eq!(label, "复制无损编码路径");
    }
}
