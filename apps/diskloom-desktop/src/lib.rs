//! Diskloom 的 GPUI Kit 桌面界面。

mod finding_list;
mod pages;
mod render;
mod volume;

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
use gpui_kit::{AppContext as _, Context, PathPromptOptions, rgb};
use volume::{VolumeInfo, discover_volumes, format_bytes, volume_for_path};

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
    selected_finding: Option<usize>,
    cleanup_selected: Vec<usize>,
    volumes: Vec<VolumeInfo>,
    selected_volume: Option<usize>,
    volume_loading: bool,
    volumes_loaded: bool,
    scan_depth: usize,
    scan_entry_limit: usize,
    clear_activity_confirm: bool,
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
            selected_finding: None,
            cleanup_selected: Vec::new(),
            volumes: Vec::new(),
            selected_volume: None,
            volume_loading: false,
            volumes_loaded: false,
            scan_depth: 32,
            scan_entry_limit: 200_000,
            clear_activity_confirm: false,
        }
    }

    /// 在后台读取卷信息，避免磁盘枚举阻塞窗口线程。
    fn ensure_volumes(&mut self, cx: &mut Context<Self>) {
        if self.volume_loading || self.volumes_loaded {
            return;
        }
        self.volume_loading = true;
        let task = cx.background_spawn(async { discover_volumes() });
        cx.spawn(async move |this, cx| {
            let volumes = task.await;
            let _ = this.update(cx, |this, cx| {
                this.selected_volume =
                    volume_for_path(&volumes, PathBuf::from(&this.root_path).as_path());
                this.volumes = volumes;
                this.volume_loading = false;
                this.volumes_loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// 打开平台目录选择器，并把用户选择的目录设为下一次扫描范围。
    fn choose_directory(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择扫描目录".into()),
        });
        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| {
                        if path.is_dir() {
                            this.root_path = path.display().to_string();
                            this.selected_volume = volume_for_path(&this.volumes, path.as_path());
                            this.status = "已选择扫描目录".to_owned();
                            this.record_activity(format!("选择扫描目录 · {}", path.display()));
                        } else {
                            this.status = "选择的路径不是目录".to_owned();
                        }
                        cx.notify();
                    });
                }
            }
            Ok(Err(error)) => {
                let _ = this.update(cx, |this, cx| {
                    this.status = format!("目录选择失败：{error}");
                    cx.notify();
                });
            }
            Err(_) => {}
            Ok(Ok(None)) => {}
        })
        .detach();
    }

    /// 在可用卷之间切换扫描根目录，作为跨平台卷选择器的最小实现。
    fn cycle_volume(&mut self, cx: &mut Context<Self>) {
        if self.scanning || self.volumes.is_empty() {
            return;
        }
        let next = self
            .selected_volume
            .map_or(0, |index| (index + 1) % self.volumes.len());
        let volume = &self.volumes[next];
        self.selected_volume = Some(next);
        self.root_path = volume.mount_point.display().to_string();
        self.status = "已选择扫描卷".to_owned();
        self.record_activity(format!("选择扫描卷 · {}", volume.mount_point.display()));
        cx.notify();
    }

    fn volume_label(&self) -> String {
        self.selected_volume
            .and_then(|index| self.volumes.get(index))
            .map(|volume| format!("{} · {}", volume.name, volume.filesystem))
            .unwrap_or_else(|| {
                if self.volume_loading {
                    "正在读取磁盘…".to_owned()
                } else {
                    "选择磁盘".to_owned()
                }
            })
    }

    /// 调整扫描深度，下一次扫描使用新的有界参数。
    fn adjust_scan_depth(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = (self.scan_depth as isize + delta).clamp(1, 64) as usize;
        self.scan_depth = next;
        cx.notify();
    }

    /// 调整目录项预算，避免扫描任务使用无界资源。
    fn adjust_entry_limit(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = (self.scan_entry_limit as isize + delta).clamp(10_000, 1_000_000) as usize;
        self.scan_entry_limit = next;
        cx.notify();
    }

    /// 清除本地活动记录，第二次点击才执行清除。
    fn clear_activity(&mut self, cx: &mut Context<Self>) {
        if !self.clear_activity_confirm {
            self.clear_activity_confirm = true;
            cx.notify();
            return;
        }
        self.activity.clear();
        self.warning_log.clear();
        self.warnings = 0;
        self.clear_activity_confirm = false;
        self.status = "活动记录已清除".to_owned();
        cx.notify();
    }

    /// 切换清理预览中的发现项选择状态。
    fn toggle_cleanup_item(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(position) = self.cleanup_selected.iter().position(|item| *item == index) {
            self.cleanup_selected.remove(position);
        } else {
            self.cleanup_selected.push(index);
        }
        cx.notify();
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.status = "正在扫描".to_owned();
        self.entries = 0;
        self.warnings = 0;
        self.findings.clear();
        self.selected_finding = None;
        self.cleanup_selected.clear();
        self.warning_log.clear();
        self.scanning = true;
        let mut request = ScanRequest::new(vec![PathBuf::from(self.root_path.clone())]);
        request.max_depth = self.scan_depth;
        request.max_entries = self.scan_entry_limit;
        let control = ScanControl::new();
        let worker_control = control.clone();
        let ui_control = control.clone();
        self.scan_control = Some(control);
        self.record_activity("扫描任务已启动".to_owned());
        let (sender, receiver) = async_channel::bounded(64);
        let worker = cx.background_spawn(async move {
            let result = scan(&request, &worker_control, |event| {
                if sender.send_blocking(event).is_err() {
                    worker_control.cancel();
                }
            });
            result.map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.apply_event(event);
                        cx.notify();
                    })
                    .is_err()
                {
                    ui_control.cancel();
                    receiver.close();
                    break;
                }
            }
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.scanning = false;
                this.scan_control = None;
                if let Err(error) = result {
                    this.status = format!("扫描失败：{error}");
                    this.record_activity(this.status.clone());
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
            ScanEvent::Progress { entries, findings } => {
                self.entries = entries;
                self.status = format!("正在扫描，已检查 {entries} 项，发现 {findings} 个候选目录");
            }
            ScanEvent::Finding(finding) => {
                self.findings.push(finding);
                self.selected_finding.get_or_insert(0);
                self.status = format!("正在扫描，已发现 {} 个候选目录", self.findings.len());
            }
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
}

impl Default for DiskloomApp {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_event_updates_visible_scan_state() {
        let mut app = DiskloomApp::new();
        app.scanning = true;
        app.apply_event(ScanEvent::Progress {
            entries: 128,
            findings: 2,
        });
        assert_eq!(app.entries, 128);
        assert!(app.status.contains("发现 2 个候选目录"));
    }

    #[test]
    fn partial_completion_explains_incomplete_reason() {
        let mut app = DiskloomApp::new();
        let mut completeness = ScanCompleteness::default();
        completeness.mark(IncompleteReason::EntryLimit);
        app.apply_event(ScanEvent::Completed {
            entries: 200_000,
            findings: 4,
            completeness,
        });
        assert!(app.status.contains("部分路径跳过"));
        assert!(app.status.contains("目录项达到上限"));
    }

    #[test]
    fn activity_history_stays_bounded() {
        let mut app = DiskloomApp::new();
        for index in 0..30 {
            app.record_activity(format!("事件 {index}"));
        }
        assert_eq!(app.activity.len(), 24);
        assert!(app.activity[0].contains("事件 6"));
    }
}
