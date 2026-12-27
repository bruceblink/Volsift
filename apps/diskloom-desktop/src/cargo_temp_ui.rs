//! 临时 Cargo 缓存入口。查找、单根扫描和清理确认各自独立。

use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{AnyElement, ClipboardItem, Context, IntoElement, ParentElement, Styled, div, px};

use super::semantic_button::SemanticClick;
use super::{DiskloomApp, muted, path_text::PathText, surface};

impl DiskloomApp {
    fn cargo_temp_path(
        &self,
        id: String,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let path = PathText::new(path);
        let copy_label = path.copy_label();
        let item = ClipboardItem::new_string(path.text.clone());
        let copy_id = format!("{id}-copy");
        let copy = Button::new(copy_id.clone())
            .accessibility_id(copy_id.clone())
            .ghost()
            .label(copy_label)
            .semantic_click(true, move |_, _, cx| cx.write_to_clipboard(item.clone()));
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(4.0))
            .child(super::finding_list::selectable_text(
                format!("{id}-text"),
                path.text,
            ))
            .child(self.overview_reveal.button(&copy_id, copy, true, cx))
    }

    pub(super) fn cargo_temp_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.cargo_temp;
        let can_toggle = !state.discovering();
        let toggle = Button::new("cargo-temp-toggle")
            .accessibility_id("cargo-temp-toggle")
            .secondary()
            .label(if state.open {
                "收起临时 Cargo 缓存"
            } else {
                "查找临时 Cargo 缓存"
            })
            .disabled(!can_toggle)
            .semantic_click(
                can_toggle,
                cx.listener(|this, _, _, cx| {
                    this.toggle_cargo_temp(cx);
                    cx.notify();
                }),
            );
        let mut row =
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    self.overview_reveal
                        .button("cargo-temp-toggle", toggle, true, cx),
                );
        if self
            .root_path
            .as_deref()
            .is_some_and(|root| state.matches(root))
        {
            row = row.child(
                div()
                    .whitespace_normal()
                    .text_color(muted())
                    .child("当前使用临时 Cargo 缓存扫描。重新扫描仍只检查所选构建根。"),
            );
        }
        row.into_any_element()
    }

    pub(super) fn cargo_temp_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.cargo_temp;
        let busy = state.discovering();
        let can_search = self.can_choose_directory()
            && !state.bases.is_empty()
            && self.cleanup_execution.operation_id.is_none()
            && !self.cleanup_execution.rescan_required;
        let (id, button) = if busy {
            (
                "cargo-temp-cancel",
                Button::new("cargo-temp-cancel")
                    .accessibility_id("cargo-temp-cancel")
                    .secondary()
                    .label("取消查找")
                    .disabled(state.cancel_requested)
                    .semantic_click(
                        !state.cancel_requested,
                        cx.listener(|this, _, _, cx| {
                            this.cancel_cargo_search();
                            cx.notify();
                        }),
                    ),
            )
        } else {
            (
                "cargo-temp-search",
                Button::new("cargo-temp-search")
                    .accessibility_id("cargo-temp-search")
                    .primary()
                    .label("确认范围并查找")
                    .disabled(!can_search)
                    .semantic_click(
                        can_search,
                        cx.listener(|this, _, _, cx| this.start_cargo_search(cx)),
                    ),
            )
        };
        let mut panel = v_flex()
            .w_full()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(surface())
            .child("临时 Cargo 构建缓存")
            .child(div().whitespace_normal().child(
                "仅在下列 macOS 临时目录内查找，最多向下 5 层。专用查找限量读取 Cargo 的 CACHEDIR.TAG 标记头，跳过仍被进程使用的构建根。数据保留在本机。查找不会修改文件。",
            ));
        if state.loading_scopes {
            panel = panel.child("正在读取系统临时目录范围");
        }
        for (index, base) in state.bases.iter().enumerate() {
            panel = panel.child(self.cargo_temp_path(format!("cargo-temp-base-{index}"), base, cx));
        }
        panel = panel.child(self.overview_reveal.button(id, button, true, cx));
        if !state.status.is_empty() {
            panel = panel.child(div().whitespace_normal().child(state.status.clone()));
        }
        panel = panel.child(div().whitespace_normal().text_color(muted()).child(
            "选择一个构建根后扫描指定缓存子目录，包括隐藏条目。仅接受至少 24 小时未修改的缓存。单根最多检查 20 万项，扫描不完整时禁止清理。编译可能重建缓存。含硬链接的缓存须逐项移入系统废纸篓。废纸篓和隔离可能不会立即释放空间。系统废纸篓的恢复由系统管理。",
        ));
        let bounds = state.page_bounds();
        for index in bounds.clone() {
            let root = &state.roots[index];
            let id = format!("cargo-temp-root-{index}");
            let path = root.clone();
            let label = PathText::new(root).text;
            let enabled = self.can_choose_directory();
            let button = Button::new(id.clone())
                .accessibility_id(id.clone())
                .secondary()
                .label("扫描此构建根")
                .accessibility_label(format!("扫描临时 Cargo 构建根 {label}"))
                .disabled(!enabled)
                .semantic_click(
                    enabled,
                    cx.listener(move |this, _, window, cx| {
                        this.select_cargo_root(path.clone(), window, cx);
                    }),
                );
            panel = panel.child(
                v_flex()
                    .w_full()
                    .gap(px(4.0))
                    .child(self.cargo_temp_path(id.clone(), root, cx))
                    .child(self.overview_reveal.button(&id, button, true, cx)),
            );
        }
        if !state.roots.is_empty() {
            let page = state.page();
            let mut navigation = h_flex().flex_wrap().gap(px(8.0)).child(format!(
                "显示 {}–{} / {}",
                bounds.start + 1,
                bounds.end,
                state.roots.len()
            ));
            for (id, label, target, enabled) in [
                (
                    "cargo-temp-prev",
                    "上一页",
                    page.saturating_sub(1),
                    page > 0,
                ),
                (
                    "cargo-temp-next",
                    "下一页",
                    page + 1,
                    bounds.end < state.roots.len(),
                ),
            ] {
                let button = Button::new(id)
                    .accessibility_id(id)
                    .secondary()
                    .label(label)
                    .disabled(!enabled)
                    .semantic_click(
                        enabled,
                        cx.listener(move |this, _, _, cx| {
                            this.cargo_temp.set_page(target);
                            cx.notify();
                        }),
                    );
                navigation = navigation.child(self.overview_reveal.button(id, button, true, cx));
            }
            panel = panel.child(navigation);
        }
        panel.into_any_element()
    }
}
