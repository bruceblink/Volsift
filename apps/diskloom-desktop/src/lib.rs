//! Diskloom 的 GPUI Kit 桌面界面。

#[cfg(all(feature = "mas-sandbox", not(target_os = "macos")))]
compile_error!("mas-sandbox requires the macOS target");
#[cfg(all(feature = "mas-sandbox", feature = "ui-acceptance"))]
compile_error!("mas-sandbox cannot be combined with synthetic UI acceptance fixtures");

#[cfg(all(feature = "ui-acceptance", not(feature = "mas-sandbox")))]
mod acceptance;
mod cleanup_execution;
mod cleanup_page;
mod cleanup_review;
mod finding_list;
mod findings_browser;
#[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
mod mas_access;
mod overview;
mod pages;
mod path_text;
mod render;
mod scan_state;
mod timing;
mod volume;

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use cleanup_execution::CleanupExecution;
use cleanup_review::CleanupReview;
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_core::ScanRequest;
use diskloom_core::{
    Confidence, Finding, FindingCategory, IncompleteReason, ScanCompleteness, ScanEvent,
};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_scanner::{ScanControl, scan};
use findings_browser::FindingsBrowser;
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use gpui_kit::PathPromptOptions;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window, rgb};
use scan_state::{FrozenLimits, ScanPhase, ScanTerminal};
use timing::{ScanTiming, wall_label};
use volume::{
    VolumeInfo, discover_volumes, format_bytes, refreshed_volume_selection, volume_for_path,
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

/// 统计完整性在所有结果视图中采用相同的文字含义。
fn completeness_label(completeness: &ScanCompleteness) -> String {
    match completeness {
        ScanCompleteness::Complete => "范围内统计完整".to_owned(),
        ScanCompleteness::Partial { reasons } => format!(
            "部分统计：{}",
            reasons
                .iter()
                .map(incomplete_reason_label)
                .collect::<Vec<_>>()
                .join("、")
        ),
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
    acceptance_fixture: bool,
    active_page: String,
    root_path: Option<PathBuf>,
    choosing_directory: bool,
    status: String,
    entries: u64,
    warnings: u64,
    findings: Vec<Finding>,
    scanning: bool,
    cancel_requested: bool,
    scan_failed: bool,
    scan_completeness: Option<ScanCompleteness>,
    scan_timing: Option<ScanTiming>,
    scan_started: bool,
    scan_terminal: Option<ScanTerminal>,
    frozen_limits: Option<FrozenLimits>,
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    scan_control: Option<ScanControl>,
    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    mas: mas_access::MasAccess,
    activity: Vec<String>,
    warning_log: Vec<String>,
    selected_finding: Option<usize>,
    findings_browser: FindingsBrowser,
    findings_search: Option<Entity<InputState>>,
    findings_search_subscription: Option<Subscription>,
    cleanup_selected: Vec<usize>,
    cleanup_review: CleanupReview,
    cleanup_execution: CleanupExecution,
    volumes: Vec<VolumeInfo>,
    selected_volume: Option<usize>,
    volume_loading: bool,
    volumes_loaded: bool,
    volume_snapshot_at: Option<SystemTime>,
    scan_depth: usize,
    scan_entry_limit: usize,
    clear_activity_confirm: bool,
}

impl DiskloomApp {
    /// 创建初始界面状态。
    pub fn new() -> Self {
        let app = Self {
            acceptance_fixture: false,
            active_page: "overview".to_owned(),
            root_path: None,
            choosing_directory: false,
            status: "请先选择扫描目录".to_owned(),
            entries: 0,
            warnings: 0,
            findings: Vec::new(),
            scanning: false,
            cancel_requested: false,
            scan_failed: false,
            scan_completeness: None,
            scan_timing: None,
            scan_started: false,
            scan_terminal: None,
            frozen_limits: None,
            #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
            scan_control: None,
            #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
            mas: mas_access::MasAccess::default(),
            activity: Vec::new(),
            warning_log: Vec::new(),
            selected_finding: None,
            findings_browser: FindingsBrowser::default(),
            findings_search: None,
            findings_search_subscription: None,
            cleanup_selected: Vec::new(),
            cleanup_review: CleanupReview::default(),
            cleanup_execution: CleanupExecution::new(),
            volumes: Vec::new(),
            selected_volume: None,
            volume_loading: false,
            volumes_loaded: false,
            volume_snapshot_at: None,
            scan_depth: 32,
            scan_entry_limit: 200_000,
            clear_activity_confirm: false,
        };
        #[cfg(all(feature = "ui-acceptance", not(feature = "mas-sandbox")))]
        let app = acceptance::configure(app);
        app
    }

    fn root_label(&self) -> String {
        self.root_path
            .as_ref()
            .map(|path| path_text::PathText::new(path).text)
            .unwrap_or_else(|| "尚未选择目录".to_owned())
    }

    fn can_choose_directory(&self) -> bool {
        let idle = !self.scanning && !self.choosing_directory && !self.cleanup_execution.running;
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        {
            idle && self.mas.can_choose()
        }
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        {
            idle
        }
    }

    fn can_start_scan(&self) -> bool {
        let ready = self.can_choose_directory() && self.root_path.is_some();
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        {
            ready && self.mas.has_selected_grant()
        }
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        {
            ready
        }
    }

    /// 新的扫描范围必须同时使旧报告和清理预览失效。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn select_root(&mut self, path: PathBuf) {
        if self.scanning || self.root_path.as_ref() == Some(&path) {
            return;
        }
        self.selected_volume = volume_for_path(&self.volumes, &path);
        self.root_path = Some(path);
        self.reset_report();
        self.status = "已选择目录，可以开始只读扫描".to_owned();
        self.record_activity(format!("选择扫描目录 · {}", self.root_label()));
    }

    fn reset_report(&mut self) {
        self.invalidate_cleanup_review();
        self.cleanup_review.page = 0;
        self.entries = 0;
        self.warnings = 0;
        self.findings.clear();
        self.selected_finding = None;
        self.reset_findings_browser();
        self.cleanup_selected.clear();
        self.warning_log.clear();
        self.scan_completeness = None;
        self.scan_timing = None;
        self.scan_started = false;
        self.scan_terminal = None;
        self.frozen_limits = None;
        self.scan_failed = false;
        self.cancel_requested = false;
        self.cleanup_execution.clear_for_new_report();
    }

    fn reset_findings_browser(&mut self) {
        self.findings_browser.reset();
        self.findings_search_subscription = None;
        self.findings_search = None;
    }

    fn ensure_findings_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_page != "findings" {
            return;
        }
        if self.findings_search.is_none() {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("搜索路径、规则、类别或原因"));
            self.findings_search_subscription =
                Some(cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_findings_search(cx);
                    }
                }));
            self.findings_search = Some(input);
        }
        self.refresh_findings_view();
    }

    fn refresh_findings_view(&mut self) {
        self.findings_browser.refresh(&self.findings);
        if self
            .selected_finding
            .is_some_and(|index| !self.findings_browser.page_indices().contains(&index))
        {
            self.selected_finding = None;
        }
    }

    fn submit_findings_search(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.findings_search else {
            return;
        };
        self.findings_browser
            .set_query(input.read(cx).value().as_ref());
        cx.notify();
    }

    fn empty_findings_message(&self) -> &'static str {
        if self.root_path.is_none() {
            "选择扫描目录后，开始只读扫描。"
        } else if self.scan_failed {
            "扫描失败。请查看状态说明，检查目录后重试。"
        } else if self.scanning && self.cancel_requested {
            "正在取消扫描，尚未收到候选目录。"
        } else if self.scanning {
            "正在扫描，尚未发现匹配规则的候选目录。"
        } else {
            match &self.scan_completeness {
                None => "尚未扫描当前目录。",
                Some(ScanCompleteness::Complete) => "本次扫描已完成，未发现匹配规则的候选目录。",
                Some(ScanCompleteness::Partial { reasons })
                    if reasons.contains(&IncompleteReason::Cancelled) =>
                {
                    "扫描已取消，尚未发现候选目录。可以重新扫描。"
                }
                Some(ScanCompleteness::Partial { .. }) => {
                    "本次扫描未发现候选目录，但统计不完整。请查看状态说明。"
                }
            }
        }
    }

    /// Initial read runs only once; manual refresh is separate from scanning.
    fn ensure_volumes(&mut self, cx: &mut Context<Self>) {
        if !self.volumes_loaded && !self.volume_loading {
            self.load_volume_snapshot(cx);
        }
    }

    fn can_refresh_volumes(&self) -> bool {
        !self.acceptance_fixture
            && !self.volume_loading
            && !self.scanning
            && !self.choosing_directory
    }

    fn refresh_volumes(&mut self, cx: &mut Context<Self>) {
        if self.can_refresh_volumes() {
            self.load_volume_snapshot(cx);
        }
    }

    fn load_volume_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.volume_loading {
            return;
        }
        self.volume_loading = true;
        let task = cx.background_spawn(async { (discover_volumes(), SystemTime::now()) });
        cx.spawn(async move |this, cx| {
            let (volumes, sampled_at) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_volume_snapshot(volumes, sampled_at);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_volume_snapshot(&mut self, volumes: Vec<VolumeInfo>, sampled_at: SystemTime) {
        let previous = self
            .selected_volume
            .and_then(|index| self.volumes.get(index));
        self.selected_volume =
            refreshed_volume_selection(previous, &volumes, self.root_path.as_deref());
        self.volumes = volumes;
        self.volume_loading = false;
        self.volumes_loaded = true;
        self.volume_snapshot_at = Some(sampled_at);
        // A capacity refresh must not alter the directory grant, scan report,
        // findings or cleanup selection.
    }

    fn volume_snapshot_label(&self) -> String {
        if self.acceptance_fixture {
            return "合成容量快照 · 不读取实际卷".to_owned();
        }
        if self.volume_loading {
            return if self.volume_snapshot_at.is_some() {
                "正在刷新 · 暂时显示上一份容量快照".to_owned()
            } else {
                "正在读取卷容量".to_owned()
            };
        }
        match self.volume_snapshot_at {
            Some(sampled_at) if self.volumes.is_empty() => {
                format!("未取得可用卷容量 · 读取时间 {}", wall_label(sampled_at))
            }
            Some(sampled_at) => format!("容量快照时间：{}", wall_label(sampled_at)),
            None => "尚未读取容量快照".to_owned(),
        }
    }

    fn scan_phase(&self) -> ScanPhase {
        if self.scanning {
            if self.scan_terminal.is_some() {
                ScanPhase::Draining
            } else if self.cancel_requested {
                ScanPhase::Cancelling
            } else if self.scan_started {
                ScanPhase::Reading
            } else {
                ScanPhase::Starting
            }
        } else if self.choosing_directory {
            ScanPhase::ChoosingDirectory
        } else if self.scan_failed {
            ScanPhase::Failed
        } else if self.scan_terminal == Some(ScanTerminal::Cancelled) {
            ScanPhase::Cancelled
        } else if let Some(completeness) = &self.scan_completeness {
            if completeness.is_complete() {
                ScanPhase::Completed
            } else {
                ScanPhase::Partial
            }
        } else if self.can_start_scan() {
            ScanPhase::Ready
        } else {
            ScanPhase::AwaitingDirectory
        }
    }

    fn can_request_cancel(&self) -> bool {
        self.scanning && !self.cancel_requested && self.scan_terminal.is_none()
    }

    fn scan_start_label(&self) -> &'static str {
        if self.scanning {
            "正在扫描…"
        } else if self.scan_terminal.is_some() || self.scan_failed {
            "重新只读扫描"
        } else {
            "开始只读扫描"
        }
    }

    fn scan_cancel_label(&self) -> &'static str {
        if self.scanning && self.scan_terminal.is_some() {
            "等待任务退出…"
        } else if self.cancel_requested {
            "正在取消…"
        } else {
            "取消扫描"
        }
    }

    fn begin_scan_task(&mut self, max_depth: usize, max_entries: usize) {
        self.frozen_limits = Some(FrozenLimits {
            max_depth,
            max_entries,
        });
        self.scan_timing = Some(ScanTiming::start());
    }

    fn scan_limits_label(&self) -> String {
        if let Some(limits) = self.frozen_limits {
            format!(
                "本次上限：目录深度 {} · 目录项 {}（不是预计总量）",
                limits.max_depth, limits.max_entries
            )
        } else if self.acceptance_fixture {
            "合成报告 · 无真实任务资源上限".to_owned()
        } else {
            format!(
                "下次上限：目录深度 {} · 目录项 {}",
                self.scan_depth, self.scan_entry_limit
            )
        }
    }

    fn fail_scan(&mut self, message: String) {
        self.invalidate_cleanup_review();
        // A worker error supersedes any earlier terminal event. Keep received
        // findings for inspection, but do not present a successful report.
        self.scan_failed = true;
        self.scan_completeness = None;
        self.status = message;
        self.record_activity(self.status.clone());
    }

    fn finish_scan_timing(&mut self) {
        if let Some(timing) = self.scan_timing.as_mut() {
            timing.finish();
        }
    }

    fn scan_timing_labels(&self) -> Vec<String> {
        self.scan_timing
            .as_ref()
            .map(ScanTiming::labels)
            .unwrap_or_else(|| {
                vec![if self.acceptance_fixture {
                    "合成报告 · 无实际扫描时间".to_owned()
                } else {
                    "尚未记录扫描任务时间".to_owned()
                }]
            })
    }

    // Weak entity updates end when the worker completes, the report changes,
    // or the window drops. The timer only repaints; it never starts a scan.
    fn start_scan_clock(&self, cx: &mut Context<Self>) {
        let Some(token) = self.scan_timing.as_ref().map(ScanTiming::token) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let running = this
                    .update(cx, |this, cx| {
                        let current = this.scanning
                            && this.scan_timing.as_ref().is_some_and(|timing| {
                                timing.is_running() && timing.token() == token
                            });
                        if current {
                            cx.notify();
                        }
                        current
                    })
                    .unwrap_or(false);
                if !running {
                    break;
                }
            }
        })
        .detach();
    }

    /// 打开平台目录选择器，并把用户选择的目录设为下一次扫描范围。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn choose_directory(&mut self, cx: &mut Context<Self>) {
        if !self.can_choose_directory() {
            return;
        }
        self.invalidate_cleanup_review();
        self.choosing_directory = true;
        cx.notify();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择扫描目录".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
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
            });
        })
        .detach();
    }

    /// 卷选择仅查看容量，不改变用户通过目录选择器确定的扫描范围。
    fn can_cycle_volume(&self) -> bool {
        self.can_choose_directory() && !self.volume_loading && !self.volumes.is_empty()
    }

    fn cycle_volume(&mut self, cx: &mut Context<Self>) {
        if !self.can_cycle_volume() {
            return;
        }
        let next = self
            .selected_volume
            .map_or(0, |index| (index + 1) % self.volumes.len());
        self.selected_volume = Some(next);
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
                    "未选择容量显示卷".to_owned()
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
        self.clear_activity_history();
        cx.notify();
    }

    fn clear_activity_history(&mut self) {
        self.activity.clear();
        self.clear_activity_confirm = false;
    }

    /// 切换清理预览中的发现项选择状态。
    fn toggle_cleanup_item(&mut self, index: usize, cx: &mut Context<Self>) {
        self.update_cleanup_selection(index);
        cx.notify();
    }

    fn update_cleanup_selection(&mut self, index: usize) {
        if index >= self.findings.len() {
            return;
        }
        self.invalidate_cleanup_review();
        if let Some(position) = self.cleanup_selected.iter().position(|item| *item == index) {
            self.cleanup_selected.remove(position);
        } else {
            self.cleanup_selected.push(index);
        }
    }

    /// 在启动后台任务前一次性冻结扫描范围和限制。
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn prepare_scan(&mut self) -> Option<(ScanRequest, ScanControl)> {
        if !self.can_start_scan() {
            return None;
        }
        let mut request = ScanRequest::new(vec![self.root_path.clone()?]);
        request.max_depth = self.scan_depth;
        request.max_entries = self.scan_entry_limit;
        self.reset_report();
        self.status = "正在准备扫描".to_owned();
        self.scanning = true;
        self.begin_scan_task(request.max_depth, request.max_entries);
        let control = ScanControl::new();
        self.scan_control = Some(control.clone());
        self.record_activity("扫描任务已启动".to_owned());
        Some((request, control))
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn finish_scan(&mut self, result: Result<(), String>) {
        self.finish_scan_timing();
        self.scanning = false;
        self.scan_control = None;
        self.cancel_requested = false;
        match result {
            Err(error) => self.fail_scan(format!("扫描失败：{error}")),
            Ok(()) if self.scan_terminal.is_none() => {
                self.fail_scan("扫描失败：后台任务没有返回终止事件".to_owned())
            }
            Ok(()) => {}
        }
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn start_scan(&mut self, cx: &mut Context<Self>) {
        let Some((request, control)) = self.prepare_scan() else {
            return;
        };
        self.start_scan_clock(cx);
        let worker_control = control.clone();
        let ui_control = control.clone();
        let (sender, receiver) = async_channel::bounded(64);
        let worker = cx.background_spawn(async move {
            // A Rust unwind must not leave the desktop permanently busy.
            // This does not catch process aborts or forcibly interrupt I/O.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scan(&request, &worker_control, |event| {
                    if sender.send_blocking(event).is_err() {
                        worker_control.cancel();
                    }
                })
                .map_err(|error| match error {
                    diskloom_scanner::ScanError::RootNotDirectory(path) => format!(
                        "扫描根目录不是目录：{}",
                        path_text::PathText::new(&path).text
                    ),
                    diskloom_scanner::ScanError::EmptyRoots => error.to_string(),
                })
            }))
            .unwrap_or_else(|_| Err("扫描后台任务异常退出".to_owned()))
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                let mut events = vec![event];
                while events.len() < 64 {
                    match receiver.try_recv() {
                        Ok(event) => events.push(event),
                        Err(_) => break,
                    }
                }
                if this
                    .update(cx, |this, cx| {
                        for event in events {
                            this.apply_event(event);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    ui_control.cancel();
                    receiver.close();
                    break;
                }
                // recv() 在通道非空时不会让出。每批显式让出，确保绘制和取消输入可运行。
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
            }
            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_scan(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 请求当前扫描停止，并保留扫描器已经发送的结果。
    fn cancel_scan(&mut self, cx: &mut Context<Self>) {
        if self.request_cancel() {
            cx.notify();
        }
    }

    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    fn request_cancel(&mut self) -> bool {
        if !self.can_request_cancel() {
            return false;
        }
        if let Some(control) = &self.scan_control {
            control.cancel();
            self.cancel_requested = true;
            self.status = "正在取消扫描".to_owned();
            self.record_activity("用户请求取消扫描".to_owned());
            return true;
        }
        false
    }

    /// 保存有限长度的活动记录，避免长时间运行导致界面状态无限增长。
    fn record_activity(&mut self, message: String) {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let seconds = timestamp % 86_400;
        self.activity.push(format!(
            "[{:02}:{:02}:{:02} UTC] {message}",
            seconds / 3_600,
            (seconds / 60) % 60,
            seconds % 60
        ));
        if self.activity.len() > 24 {
            self.activity.remove(0);
        }
    }

    fn apply_event(&mut self, event: ScanEvent) {
        // For this single-root task, terminal events are final. The consumer
        // drains its channel before releasing admission. No late progress,
        // finding or warning can overwrite a completed or failed report.
        if self.scan_terminal.is_some() || self.scan_failed {
            return;
        }
        self.invalidate_cleanup_review();
        match event {
            ScanEvent::Started { root } => {
                self.selected_volume = volume_for_path(&self.volumes, &root);
                self.root_path = Some(root);
                self.scan_started = true;
                if !self.cancel_requested {
                    self.status = "正在读取与统计目录".to_owned();
                }
                self.record_activity(format!("开始扫描 · {}", self.root_label()));
            }
            ScanEvent::Progress { entries, findings } => {
                self.entries = entries;
                if !self.cancel_requested {
                    self.status =
                        format!("正在扫描，已检查 {entries} 项，发现 {findings} 个候选目录");
                }
            }
            ScanEvent::Finding(finding) => {
                self.findings.push(finding);
                self.selected_finding.get_or_insert(0);
                if !self.cancel_requested {
                    self.status = format!("正在扫描，已发现 {} 个候选目录", self.findings.len());
                }
            }
            ScanEvent::Warning { path, message } => {
                self.warnings = self.warnings.saturating_add(1);
                let warning = format!("{} · {}", path_text::PathText::new(&path).text, message);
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
                self.scan_terminal = Some(ScanTerminal::Completed);
                self.status = completion_status("扫描完成", findings, &completeness);
                self.scan_completeness = Some(completeness);
                self.record_activity(self.status.clone());
            }
            ScanEvent::Cancelled {
                entries,
                findings,
                completeness,
            } => {
                self.entries = entries;
                self.scan_terminal = Some(ScanTerminal::Cancelled);
                let mut completeness = completeness;
                completeness.mark(IncompleteReason::Cancelled);
                self.status = completion_status("扫描已取消，保留", findings, &completeness);
                self.scan_completeness = Some(completeness);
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

impl Drop for DiskloomApp {
    fn drop(&mut self) {
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        if let Some(control) = &self.scan_control {
            control.cancel();
        }
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        self.mas.cancel_on_drop();
    }
}

#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
mod tests;
