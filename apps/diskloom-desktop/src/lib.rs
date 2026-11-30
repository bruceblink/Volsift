//! Diskloom 的 GPUI Kit 桌面界面。

use std::{env, path::PathBuf};

use diskloom_core::{Finding, ScanEvent, ScanRequest};
use diskloom_scanner::{ScanControl, scan};
use gpui_kit::component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement, Render, Styled, Window, div, px, rgb,
};

const NAV_ITEMS: [(&str, &str); 6] = [
    ("overview", "概览"),
    ("scan", "扫描"),
    ("findings", "发现项"),
    ("cleanup", "清理预览"),
    ("activity", "活动"),
    ("settings", "设置"),
];
fn canvas() -> gpui_kit::Rgba {
    rgb(0x0B1220)
}
fn surface() -> gpui_kit::Rgba {
    rgb(0x151C2A)
}
fn surface_raised() -> gpui_kit::Rgba {
    rgb(0x1E2738)
}
fn muted() -> gpui_kit::Rgba {
    rgb(0xA8B4C7)
}
fn border() -> gpui_kit::Rgba {
    rgb(0x344056)
}

/// Diskloom 的桌面状态和界面。
pub struct DiskloomApp {
    active_page: String,
    root_path: String,
    status: String,
    entries: u64,
    warnings: u64,
    findings: Vec<Finding>,
}

impl DiskloomApp {
    /// 创建初始界面状态。
    pub fn new() -> Self {
        Self {
            active_page: "overview".to_owned(),
            root_path: env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .display()
                .to_string(),
            status: "准备扫描".to_owned(),
            entries: 0,
            warnings: 0,
            findings: Vec::new(),
        }
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        self.status = "正在扫描".to_owned();
        self.entries = 0;
        self.warnings = 0;
        self.findings.clear();
        let request = ScanRequest::new(vec![PathBuf::from(self.root_path.clone())]);
        let control = ScanControl::new();
        let mut events = Vec::new();
        if let Err(error) = scan(&request, &control, |event| events.push(event)) {
            self.status = format!("扫描失败：{error}");
            cx.notify();
            return;
        }
        for event in events {
            self.apply_event(event);
        }
        cx.notify();
    }

    fn apply_event(&mut self, event: ScanEvent) {
        match event {
            ScanEvent::Started { root } => self.root_path = root.display().to_string(),
            ScanEvent::Finding(finding) => self.findings.push(finding),
            ScanEvent::Warning { .. } => self.warnings += 1,
            ScanEvent::Completed {
                entries, findings, ..
            } => {
                self.entries = entries;
                self.status = format!("扫描完成，发现 {findings} 个候选目录");
            }
            ScanEvent::Cancelled {
                entries, findings, ..
            } => {
                self.entries = entries;
                self.status = format!("扫描已取消，保留 {findings} 个候选目录");
            }
        }
    }

    fn page_content(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.active_page.as_str() {
            "scan" => self.scan_page(cx),
            "findings" => self.findings_page(),
            "cleanup" => self.cleanup_page(),
            "activity" => self.activity_page(),
            "settings" => self.settings_page(),
            _ => self.overview_page(cx),
        }
    }

    fn overview_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "磁盘概览",
            "了解磁盘空间使用情况，发现可解释的开发产物和缓存。",
            v_flex()
                .gap(px(16.0))
                .child(self.disk_summary())
                .child(
                    Button::new("start-scan")
                        .primary()
                        .label("▶  开始只读扫描")
                        .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                )
                .child(self.finding_list()),
        )
    }

    fn scan_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "扫描",
            "扫描器读取元数据，并按规则识别开发产物和工具缓存。",
            v_flex()
                .gap(px(12.0))
                .children(["目录", "规则", "结果"].into_iter().map(|stage| {
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .child(stage)
                }))
                .child(div().text_color(muted()).child(self.status.clone()))
                .child(
                    Button::new("scan-now")
                        .primary()
                        .label("开始只读扫描")
                        .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                ),
        )
    }

    fn findings_page(&self) -> AnyElement {
        self.panel(
            "发现项",
            "每条结果都包含规则依据、估算空间和可信度。",
            self.finding_list(),
        )
    }

    fn cleanup_page(&self) -> AnyElement {
        self.panel(
            "清理预览",
            "清理执行需要清单预览、二次确认、回收站或隔离区，以及完成后的重新扫描。",
            v_flex().gap(px(12.0)).child(
                div()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(surface_raised())
                    .child("当前版本只展示结果，不执行清理。"),
            ),
        )
    }

    fn activity_page(&self) -> AnyElement {
        self.panel(
            "活动",
            "查看扫描开始、完成、取消和路径警告。",
            v_flex()
                .gap(px(12.0))
                .child(format!("当前状态  {}", self.status))
                .child(format!("已检查目录项  {}", self.entries))
                .child(format!("路径警告  {}", self.warnings)),
        )
    }

    fn settings_page(&self) -> AnyElement {
        self.panel(
            "设置",
            "控制扫描范围和资源上限。",
            v_flex()
                .gap(px(12.0))
                .child("默认扫描目录  当前工作目录")
                .child("最大深度  32")
                .child("最大目录项数  200000")
                .child("本地优先  扫描内容不会上传"),
        )
    }

    fn panel(
        &self,
        title: &'static str,
        description: &'static str,
        body: impl IntoElement,
    ) -> AnyElement {
        v_flex()
            .size_full()
            .gap(px(14.0))
            .p(px(28.0))
            .bg(canvas())
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().text_color(muted()).child(description))
            .child(body)
            .into_any_element()
    }

    fn disk_summary(&self) -> AnyElement {
        v_flex()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(surface())
            .border_1()
            .border_color(border())
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("494 GB"),
            )
            .child(div().text_lg().child("Macintosh HD · APFS"))
            .child(
                div()
                    .text_color(muted())
                    .child(format!("当前目录  {}", self.root_path)),
            )
            .child(div().text_color(muted()).child(format!(
                "已检查 {} 项 · 警告 {} 条",
                self.entries, self.warnings
            )))
            .into_any_element()
    }

    fn finding_list(&self) -> AnyElement {
        let rows = self
            .findings
            .iter()
            .map(|finding| {
                div()
                    .p(px(14.0))
                    .border_1()
                    .border_color(border())
                    .child(format!(
                        "{} · {} · {} 字节",
                        finding.rule_id,
                        finding.path.display(),
                        finding.bytes
                    ))
            })
            .collect::<Vec<_>>();
        v_flex()
            .gap(px(8.0))
            .children(if rows.is_empty() {
                vec![div().p(px(14.0)).child("扫描后将在这里显示候选目录")]
            } else {
                rows
            })
            .into_any_element()
    }
}

impl Default for DiskloomApp {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for DiskloomApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_page = self.active_page.clone();
        let sidebar = v_flex()
            .w(px(210.0))
            .h_full()
            .p(px(16.0))
            .gap(px(8.0))
            .bg(surface())
            .children(NAV_ITEMS.into_iter().map(|(key, label)| {
                let key = key.to_owned();
                let selected = active_page == key;
                Button::new(format!("nav-{key}"))
                    .ghost()
                    .selected(selected)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_page = key.clone();
                        cx.notify();
                    }))
            }));
        v_flex()
            .size_full()
            .bg(canvas())
            .child(
                h_flex()
                    .h(px(56.0))
                    .px(px(20.0))
                    .items_center()
                    .gap(px(10.0))
                    .border_b_1()
                    .border_color(border())
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("◈  Diskloom"),
                    )
                    .child(div().flex_1())
                    .child(div().text_color(muted()).child("✓ 只读 · 安全")),
            )
            .child(
                h_flex()
                    .flex_1()
                    .child(sidebar)
                    .child(self.page_content(cx)),
            )
    }
}
