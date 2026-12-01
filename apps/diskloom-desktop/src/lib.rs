//! Diskloom 的 GPUI Kit 桌面界面。

mod render;

use std::{
    env,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use diskloom_core::{
    Confidence, Finding, FindingCategory, IncompleteReason, ScanCompleteness, ScanEvent,
    ScanRequest,
};
use diskloom_scanner::{ScanControl, scan};
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, IntoElement, ParentElement, Styled, div, px, rgb,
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
// 视觉 token 统一来自方向 1 设计图，状态颜色不能单独承担语义。
fn brand_cyan() -> gpui_kit::Rgba {
    rgb(0x31D7E9)
}
fn brand_lime() -> gpui_kit::Rgba {
    rgb(0xB7F34A)
}
fn success() -> gpui_kit::Rgba {
    rgb(0x4ED17B)
}
fn warning() -> gpui_kit::Rgba {
    rgb(0xF4B64B)
}

// 将扫描器的完整性结果转换为用户可理解的状态文字。
fn completion_status(prefix: &str, findings: u64, completeness: &ScanCompleteness) -> String {
    if completeness.is_complete() {
        return format!("{prefix} {findings} 个候选目录");
    }
    let reasons = match completeness {
        ScanCompleteness::Complete => "未知原因".to_owned(),
        ScanCompleteness::Partial { reasons } => reasons
            .iter()
            .map(incomplete_reason_label)
            .collect::<Vec<_>>()
            .join("、"),
    };
    format!("{prefix} {findings} 个候选目录，部分路径跳过：{reasons}")
}

fn incomplete_reason_label(reason: &IncompleteReason) -> &'static str {
    match reason {
        IncompleteReason::EntryLimit => "目录项达到上限",
        IncompleteReason::DepthLimit => "目录深度达到上限",
        IncompleteReason::IoError => "路径读取失败",
        IncompleteReason::IdentityUnavailable => "文件身份不可用",
        IncompleteReason::Cancelled => "用户取消",
    }
}

fn category_label(category: FindingCategory) -> &'static str {
    match category {
        FindingCategory::GeneratedArtifact => "构建产物",
        FindingCategory::DependencyInstall => "依赖目录",
        FindingCategory::ToolCache => "工具缓存",
        FindingCategory::ModelCache => "模型存储",
    }
}

fn confidence_label(confidence: Confidence) -> &'static str {
    match confidence {
        Confidence::High => "高",
        Confidence::Medium => "中",
        Confidence::Low => "低",
    }
}

/// Diskloom 的桌面状态和界面。
pub struct DiskloomApp {
    active_page: String,
    root_path: String,
    status: String,
    entries: u64,
    warnings: u64,
    findings: Vec<Finding>,
    scanning: bool,
    scan_control: Option<ScanControl>,
    activity: Vec<String>,
    warning_log: Vec<String>,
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
            scanning: false,
            scan_control: None,
            activity: Vec::new(),
            warning_log: Vec::new(),
        }
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.status = "正在扫描".to_owned();
        self.entries = 0;
        self.warnings = 0;
        self.findings.clear();
        self.warning_log.clear();
        self.scanning = true;
        let request = ScanRequest::new(vec![PathBuf::from(self.root_path.clone())]);
        let control = ScanControl::new();
        let worker_control = control.clone();
        self.scan_control = Some(control);
        self.record_activity("扫描任务已启动".to_owned());
        let task = cx.background_spawn(async move {
            let mut events = Vec::new();
            let result = scan(&request, &worker_control, |event| events.push(event));
            result.map(|_| events).map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.scanning = false;
                this.scan_control = None;
                match result {
                    Ok(events) => events.into_iter().for_each(|event| this.apply_event(event)),
                    Err(error) => {
                        this.status = format!("扫描失败：{error}");
                        this.record_activity(this.status.clone());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 请求当前扫描停止，并保留扫描器已经发送的结果。
    fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = &self.scan_control {
            control.cancel();
            self.status = "正在取消扫描".to_owned();
            self.record_activity("用户请求取消扫描".to_owned());
            cx.notify();
        }
    }

    /// 保存有限长度的活动记录，避免长时间运行导致界面状态无限增长。
    fn record_activity(&mut self, message: String) {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        self.activity.push(format!("[{timestamp}] {message}"));
        if self.activity.len() > 24 {
            self.activity.remove(0);
        }
    }

    fn apply_event(&mut self, event: ScanEvent) {
        match event {
            ScanEvent::Started { root } => {
                self.root_path = root.display().to_string();
                self.record_activity(format!("开始扫描 · {}", root.display()));
            }
            ScanEvent::Finding(finding) => self.findings.push(finding),
            ScanEvent::Warning { path, message } => {
                self.warnings += 1;
                let warning = format!("{} · {}", path.display(), message);
                self.warning_log.push(warning.clone());
                if self.warning_log.len() > 24 {
                    self.warning_log.remove(0);
                }
                self.record_activity(format!("路径警告 · {warning}"));
            }
            ScanEvent::Completed {
                entries,
                findings,
                completeness,
            } => {
                self.entries = entries;
                self.status = completion_status("扫描完成", findings, &completeness);
                self.record_activity(self.status.clone());
            }
            ScanEvent::Cancelled {
                entries,
                findings,
                completeness,
            } => {
                self.entries = entries;
                self.status = completion_status("扫描已取消，保留", findings, &completeness);
                self.record_activity(self.status.clone());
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
                .child(
                    h_flex()
                        .gap(px(16.0))
                        .child(div().flex_1().child(self.disk_summary()))
                        .child(div().flex_1().child(self.volume_details())),
                )
                .child(
                    Button::new("start-scan")
                        .primary()
                        .disabled(self.scanning)
                        .label(if self.scanning {
                            "正在扫描…"
                        } else {
                            "▶  开始只读扫描"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                )
                .child(self.scan_action_hint(cx))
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
                .child(format!("扫描范围  {}", self.root_path))
                .child(div().text_color(muted()).child(self.status.clone()))
                .child(format!(
                    "已检查 {} 项 · 发现 {} 项 · 警告 {} 条",
                    self.entries,
                    self.findings.len(),
                    self.warnings
                ))
                .child(
                    h_flex()
                        .gap(px(10.0))
                        .child(
                            Button::new("scan-now")
                                .primary()
                                .disabled(self.scanning)
                                .label(if self.scanning {
                                    "正在扫描…"
                                } else {
                                    "开始只读扫描"
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                        )
                        .child(self.cancel_button(cx)),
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
        let records = if self.activity.is_empty() {
            vec![
                div()
                    .text_color(muted())
                    .child("完成一次扫描后将在这里显示活动记录"),
            ]
        } else {
            self.activity
                .iter()
                .rev()
                .map(|entry| div().p(px(10.0)).bg(surface_raised()).child(entry.clone()))
                .collect()
        };
        self.panel(
            "活动",
            "查看扫描开始、完成、取消和路径警告。",
            v_flex()
                .gap(px(12.0))
                .child(format!("当前状态  {}", self.status))
                .child(format!("已检查目录项  {}", self.entries))
                .child(format!("路径警告  {}", self.warnings))
                .children(records)
                .children(self.warning_log.iter().rev().map(|entry| {
                    div()
                        .p(px(10.0))
                        .text_color(warning())
                        .child(format!("⚠ {entry}"))
                })),
        )
    }

    fn settings_page(&self) -> AnyElement {
        self.panel(
            "设置",
            "控制扫描范围和资源上限。",
            v_flex()
                .gap(px(12.0))
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .child(format!("扫描范围\n{}", self.root_path)),
                )
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .child("扫描限制\n最大深度 32 · 最大目录项数 200000"),
                )
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .text_color(success())
                        .child("本地数据\n扫描内容不会上传，清理执行器尚未启用"),
                ),
        )
    }

    fn scan_action_hint(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .gap(px(12.0))
            .child(
                div()
                    .text_color(muted())
                    .child("✓ 只读安全：只读取文件和目录元数据，不修改文件。"),
            )
            .child(self.cancel_button(cx))
            .into_any_element()
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("cancel-scan")
            .ghost()
            .disabled(!self.scanning)
            .label("取消扫描")
            .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx)))
            .into_any_element()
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
            .p(px(32.0))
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
                h_flex()
                    .h(px(12.0))
                    .rounded(px(6.0))
                    .bg(surface_raised())
                    .child(
                        div()
                            .w(px(220.0))
                            .h_full()
                            .rounded(px(6.0))
                            .bg(brand_cyan()),
                    )
                    .child(div().flex_1().h_full().rounded(px(6.0)).bg(brand_lime())),
            )
            .child(
                div()
                    .text_color(muted())
                    .child("空间图 · 卷级容量与可解释来源"),
            )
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

    fn volume_details(&self) -> AnyElement {
        v_flex()
            .gap(px(12.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(surface())
            .border_1()
            .border_color(border())
            .child(div().text_lg().child("当前磁盘"))
            .child(div().text_color(muted()).child("Macintosh HD · APFS"))
            .child(
                div()
                    .text_color(muted())
                    .child("使用率  可在完成扫描后估算"),
            )
            .child(
                div()
                    .text_color(muted())
                    .child(format!("扫描目录  {}", self.root_path)),
            )
            .child(
                div()
                    .text_color(success())
                    .child("✓ 本地优先 · 不上传扫描内容"),
            )
            .into_any_element()
    }

    fn finding_list(&self) -> AnyElement {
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

impl Default for DiskloomApp {
    fn default() -> Self {
        Self::new()
    }
}
