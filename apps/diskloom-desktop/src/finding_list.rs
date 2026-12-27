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
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, px,
};

use super::visual::TextRole;
use super::{
    DiskloomApp, border, brand_cyan, category_label, completeness_label, confidence_label,
    format_bytes, muted, success, surface, surface_raised, warning,
};
use super::{
    detail_focus::{DetailOrigin, DetailTarget},
    path_text::PathText,
    semantic_button::SemanticClick,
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
    Button::new(id.clone())
        .accessibility_id(id)
        .ghost()
        .h(super::visual::control_height(40.0))
        .label(label)
        .semantic_click(true, move |_, _, cx| cx.write_to_clipboard(item.clone()))
}

fn path_clipboard_item(path: &Path) -> (ClipboardItem, &'static str) {
    let path = PathText::new(path);
    let label = path.copy_label();
    (ClipboardItem::new_string(path.text), label)
}

/// 一张候选目录卡片，明确区分逻辑长度、完整性与处理方式。
pub(super) fn finding_card(finding: &Finding, prefix: &str, index: usize, selected: bool) -> Div {
    finding_card_with_actions(finding, prefix, index, selected, None, false)
}

/// Findings keyboard navigation scrolls direct card children. Keep its
/// action row before arbitrarily long path/reason text so the first visible
/// portion of a tall card contains the focus target. Other callers keep the
/// original card content and attach their own actions after it.
pub(super) fn finding_card_with_actions(
    finding: &Finding,
    prefix: &str,
    index: usize,
    selected: bool,
    actions: Option<AnyElement>,
    actions_first: bool,
) -> Div {
    let (before, after) = if actions_first {
        (actions, None)
    } else {
        (None, actions)
    };
    let path = PathText::new(&finding.path);
    let identity = h_flex()
        .flex_wrap()
        .gap(px(10.0))
        .child(
            TextRole::Value
                .element()
                .text_color(brand_cyan())
                .child(category_label(finding.category)),
        )
        .child(
            TextRole::Description
                .element()
                .child(finding.rule_id.clone()),
        )
        .child(
            TextRole::Description
                .element()
                .child(format!("可信度 {}", confidence_label(finding.confidence))),
        );
    let identity = if prefix == "sheet" {
        identity
            .id("finding-detail-body-start")
            .role(Role::Group)
            .accessibility_id("finding-detail-body-start")
            .aria_label("发现项识别信息")
            .into_any_element()
    } else {
        identity.into_any_element()
    };
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .p(px(16.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(if selected { brand_cyan() } else { border() })
        .bg(surface_raised())
        .children(before)
        .child(identity)
        .children(after)
        .child(selectable_text(format!("{prefix}-path-{index}"), path.text))
        .children(path.encoded.then(|| {
            div()
                .whitespace_normal()
                .text_color(muted())
                .child("此路径使用无损十六进制编码，需解码后使用。")
        }))
        .child(
            TextRole::Value
                .element()
                .child(if finding.artifact_pending() {
                    "目录大小：待统计".to_owned()
                } else if !finding.completeness.is_complete() && finding.bytes == 0 {
                    "逻辑长度未知 · 部分统计".to_owned()
                } else {
                    format!(
                        "逻辑长度 {} · {} 字节 · {} 项",
                        format_bytes(finding.bytes),
                        finding.bytes,
                        finding.item_count
                    )
                }),
        )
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
            TextRole::Description
                .element()
                .child(finding.reason.clone()),
        )
        .child(div().text_color(success()).child("仅报告 · 不执行清理"))
}

impl DiskloomApp {
    /// 概览按设计图显示密集行；每行按钮打开原报告对应的详情。
    pub(super) fn finding_list(
        &self,
        top_indices: &[usize],
        side_by_side: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut section = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .border_t_1()
            .border_color(border())
            .pt(px(14.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(TextRole::Section.element().flex_1().child("重点发现"))
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(10.0))
                            .bg(surface_raised())
                            .text_sm()
                            .text_color(muted())
                            .whitespace_normal()
                            .child(format!("当前状态：{}", self.scan_phase().label())),
                    )
                    .child(
                        self.overview_reveal.button(
                            "open-all-findings",
                            Button::new("open-all-findings")
                                .accessibility_id("open-all-findings")
                                .link()
                                .compact()
                                .label(format!("查看全部 {} 项", self.findings.len()))
                                .semantic_click(
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.reset_findings_browser();
                                        this.active_page = "findings".to_owned();
                                        cx.notify();
                                    }),
                                ),
                            true,
                            cx,
                        ),
                    ),
            );

        if self.findings.is_empty() {
            section = section.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(border())
                    .bg(surface_raised())
                    .whitespace_normal()
                    .text_color(muted())
                    .child(self.empty_findings_message()),
            );
        } else {
            section = section.child(self.overview_finding_rows(top_indices, side_by_side, cx));
            if self.findings.len() > top_indices.len() {
                section = section.child(
                    div()
                        .text_color(muted())
                        .text_sm()
                        .whitespace_normal()
                        .child(format!(
                            "按逻辑长度降序显示前 {} 项；其余 {} 项可在发现项页面查看。",
                            top_indices.len(),
                            self.findings.len() - top_indices.len()
                        )),
                );
            }
        }
        section.into_any_element()
    }
    fn overview_finding_rows(
        &self,
        top_indices: &[usize],
        side_by_side: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(border())
            .bg(surface_raised())
            .overflow_hidden()
            .children(
                top_indices
                    .iter()
                    .filter_map(|&index| self.findings.get(index).map(|finding| (index, finding)))
                    .enumerate()
                    .map(|(row, (index, finding))| {
                        let target = self.detail_target(DetailOrigin::Overview, index, cx);
                        let focus = target.focus.clone();
                        self.overview_reveal
                            .button_with_focus(
                                &format!("overview-finding-{index}"),
                                &focus,
                                overview_finding_row(
                                    target,
                                    finding,
                                    self.artifact_source(index),
                                    row + 1 < top_indices.len(),
                                    side_by_side,
                                    cx,
                                ),
                                true,
                            )
                            .w_full()
                    }),
            )
    }
}

/// 使用按钮作为整行交互区，支持鼠标、键盘和有明确名称的辅助技术入口。
fn overview_finding_row(
    target: DetailTarget,
    finding: &Finding,
    source: Option<String>,
    show_separator: bool,
    side_by_side: bool,
    cx: &mut Context<DiskloomApp>,
) -> Button {
    let index = target.index();
    let path = PathText::new(&finding.path);
    let name = finding
        .path
        .file_name()
        .map(|name| {
            let name = PathText::new(Path::new(name));
            if name.encoded {
                "无损编码目录名称".to_owned()
            } else {
                name.text
            }
        })
        .unwrap_or_else(|| path.text.clone());
    let (path_label, path_note) = overview_path_summary(&path.text, path.encoded);
    let detail_name = format!(
        "打开 {name} 详情。路径：{path_label}。{} · 规则 {}。容量 {}，可信度 {}。{}。{}。{}",
        category_label(finding.category),
        finding.rule_id,
        DiskloomApp::finding_size_label(finding),
        confidence_label(finding.confidence),
        completeness_label(&finding.completeness),
        finding.reason,
        source.as_deref().unwrap_or("")
    );
    let content =
        overview_finding_content(finding, side_by_side, name, path_label, path_note, source);
    let row = Button::new(format!("overview-finding-{index}"))
        .accessibility_id(format!("overview-finding-{index}"))
        .ghost()
        .w_full()
        .min_w(px(0.0))
        // GPUI 按钮默认使用固定高度。路径或规则换行时，行高随内容增加。
        .h_auto()
        .min_h(px(68.0))
        .justify_start()
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(0.0))
        .when(show_separator, |button| {
            button.border_b_1().border_color(border())
        })
        .bg(surface_raised())
        .accessibility_label(detail_name)
        .semantic_click(
            true,
            cx.listener(move |this, _, window, cx| {
                this.open_finding_detail(target.clone(), window, cx)
            }),
        );
    row.child(content)
}

/// 把路径和目录名称放在同一列，紧凑窗口仍允许路径换行。
fn overview_finding_identity(
    name: String,
    path_label: String,
    path_note: Option<&'static str>,
) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            h_flex()
                .w_full()
                .min_w(px(0.0))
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
                ),
        )
        .child(
            div()
                .ml(px(24.0))
                .min_w(px(0.0))
                .whitespace_normal()
                .text_sm()
                .text_color(muted())
                .child(path_label),
        )
        .children(path_note.map(|note| {
            div()
                .ml(px(24.0))
                .min_w(px(0.0))
                .whitespace_normal()
                .text_sm()
                .text_color(muted())
                .child(note)
        }))
}

/// 依据可用宽度排列容量、可信度和规则说明。
fn overview_finding_content(
    finding: &Finding,
    side_by_side: bool,
    name: String,
    path_label: String,
    path_note: Option<&'static str>,
    source: Option<String>,
) -> Div {
    let identity = overview_finding_identity(name, path_label, path_note);
    let confidence_color = match finding.confidence {
        diskloom_core::Confidence::High => success(),
        diskloom_core::Confidence::Medium => warning(),
        diskloom_core::Confidence::Low => muted(),
    };
    // 部分统计在概览中直接标出，详细原因可在当前行和详情内查看。
    let details = v_flex()
        .min_w(px(if side_by_side { 220.0 } else { 0.0 }))
        .flex_1()
        .whitespace_normal()
        .text_sm()
        .text_color(muted())
        .child(div().child(format!(
            "{} · {} · {}",
            category_label(finding.category),
            finding.rule_id,
            finding.reason
        )))
        .children(source.map(|line| div().whitespace_normal().child(line)))
        .children((!finding.completeness.is_complete()).then(|| {
            div()
                .text_color(warning())
                .child(completeness_label(&finding.completeness))
        }));
    let size = div()
        .min_w(px(90.0))
        .whitespace_normal()
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(DiskloomApp::finding_size_label(finding));
    let confidence = div()
        .min_w(px(68.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(9.0))
        .bg(surface())
        .text_color(confidence_color)
        .whitespace_normal()
        .child(format!("可信度 {}", confidence_label(finding.confidence)));

    if side_by_side {
        h_flex()
            .w_full()
            .min_w(px(0.0))
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .child(identity)
            .child(size)
            .child(confidence)
            .child(details)
    } else {
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .child(identity)
                    .child(size),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(confidence)
                    .child(details),
            )
    }
}

/// 长路径和非 Unicode 路径会明确标出摘要状态；详情保留完整无损表示。
fn overview_path_summary(path: &str, encoded: bool) -> (String, Option<&'static str>) {
    if encoded {
        return (
            "无损编码路径（概览已摘要）".to_owned(),
            Some("查看详情可读取并复制完整编码"),
        );
    }
    let chars = path.chars().collect::<Vec<_>>();
    if chars.len() <= 96 {
        return (path.to_owned(), None);
    }
    let start = chars.iter().take(48).collect::<String>();
    let end = chars[chars.len() - 32..].iter().collect::<String>();
    (
        format!("{start}…{end}"),
        Some("路径已摘要；查看详情可读取并复制完整路径"),
    )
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
