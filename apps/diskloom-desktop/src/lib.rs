//! Volsift 的 GPUI Kit 桌面界面。

#[cfg(all(feature = "mas-sandbox", not(target_os = "macos")))]
compile_error!("mas-sandbox requires the macOS target");
#[cfg(all(feature = "mas-sandbox", feature = "ui-acceptance"))]
compile_error!("mas-sandbox cannot be combined with synthetic UI acceptance fixtures");

#[cfg(all(feature = "ui-acceptance", not(feature = "mas-sandbox")))]
mod acceptance;
mod activity;
mod activity_state;
mod artifact_state;
#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
mod artifact_state_tests;
mod artifact_ui;
#[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
mod background_scan;
#[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
mod background_settings;
#[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
mod cargo_temp;
#[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
mod cargo_temp_tasks;
#[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
mod cargo_temp_ui;
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
mod cleanup_direct;
mod cleanup_execution;
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
mod cleanup_jobs;
mod cleanup_page;
mod cleanup_preview;
mod cleanup_preview_layout;
mod cleanup_review;
mod detail_focus;
mod finding_list;
mod findings_browser;
mod findings_page;
#[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
pub mod macos_background;
#[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
mod mas_access;
mod overview;
mod overview_page;
mod pages;
mod path_text;
mod render;
mod scan_controls;
mod scan_labels;
mod scan_state;
mod scan_task;
mod semantic_button;
mod settings;
mod settings_reveal;
mod settings_ui;
pub mod sunburst;
mod sunburst_chart;
mod text_scale;
mod timing;
mod usage_browser;
mod usage_browser_view;
mod usage_snapshot;
mod visual;
mod volume;

use std::{path::PathBuf, time::SystemTime};

use activity::{ACTIVITY_LIMIT, ActivityEntry, ActivityFilter, ActivityKind};
use cleanup_execution::CleanupExecution;
use cleanup_review::CleanupReview;
use diskloom_core::{Confidence, Finding, FindingCategory, IncompleteReason, ScanCompleteness};
#[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
use diskloom_scanner::ScanControl;
use findings_browser::FindingsBrowser;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};
use scan_labels::{completeness_label, completion_status};
use scan_state::{FrozenLimits, ScanPhase, ScanTerminal};
use timing::{ScanTiming, wall_label};
use usage_browser::UsageBrowser;
pub use usage_browser_view::bind_usage_keyboard;
use usage_snapshot::SnapshotSlot;
pub use usage_snapshot::UsageSnapshot;
use uuid::Uuid;
pub use visual::configure_theme;

/// Public product name shared by the native window and sidebar.
pub const PRODUCT_NAME: &str = "Volsift";

/// Development application identity, not proof of Apple App ID registration.
pub const PRODUCT_APP_ID: &str = "io.github.bruceblink.volsift";
use visual::{border, brand_cyan, canvas, muted, success, surface, surface_raised, warning};
use volume::{
    VolumeInfo, discover_volumes, format_bytes, refreshed_volume_selection, volume_for_path,
};
#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
use {diskloom_core::ScanEvent, diskloom_scanner::scan, std::time::Duration};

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

/// Volsift 的桌面状态和界面。
pub struct DiskloomApp {
    #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
    cargo_temp: cargo_temp::CargoTempState,
    #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
    background_scan: background_scan::BackgroundScan,
    acceptance_fixture: bool,
    acceptance_real_scan: bool,
    acceptance_volume_fixture: bool,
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
    usage_snapshot: SnapshotSlot,
    artifacts: artifact_state::ArtifactSession,
    usage_browser: UsageBrowser,
    usage_focus_handle: Option<gpui_kit::FocusHandle>,
    usage_list_scroll: gpui_kit::ScrollHandle,
    scan_started: bool,
    scan_terminal: Option<ScanTerminal>,
    frozen_limits: Option<FrozenLimits>,
    #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
    scan_control: Option<ScanControl>,
    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    mas: mas_access::MasAccess,
    activity: Vec<ActivityEntry>,
    activity_filter: ActivityFilter,
    activity_detail: Option<Uuid>,
    scan_activity_id: Option<Uuid>,
    warning_log: Vec<String>,
    selected_finding: Option<usize>,
    detail_focus: detail_focus::DetailFocus,
    findings_browser: FindingsBrowser,
    scan_reveal: settings_reveal::PageReveal,
    overview_reveal: settings_reveal::PageReveal,
    findings_scroll: gpui_kit::ScrollHandle,
    findings_reveal: settings_reveal::PageReveal,
    findings_header_reveal: settings_reveal::PageReveal,
    cleanup_preview_reveal: settings_reveal::PageReveal,
    cleanup_preview_key: Option<(Option<u64>, usize, bool)>,
    findings_scroll_revision: u64,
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
    include_hidden: bool,
    settings: settings::SettingsState,
    settings_reveal: settings_reveal::PageReveal,
    clear_activity_confirm: Option<Uuid>,
}

impl DiskloomApp {
    /// 创建初始界面状态。
    pub fn new() -> Self {
        let findings_reveal = settings_reveal::PageReveal::default();
        let app = Self {
            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
            cargo_temp: cargo_temp::CargoTempState::default(),
            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
            background_scan: background_scan::BackgroundScan::default(),
            acceptance_fixture: false,
            acceptance_real_scan: false,
            acceptance_volume_fixture: false,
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
            usage_snapshot: SnapshotSlot::default(),
            artifacts: artifact_state::ArtifactSession::default(),
            usage_browser: UsageBrowser::default(),
            usage_focus_handle: None,
            usage_list_scroll: gpui_kit::ScrollHandle::new(),
            scan_started: false,
            scan_terminal: None,
            frozen_limits: None,
            #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
            scan_control: None,
            #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
            mas: mas_access::MasAccess::default(),
            activity: Vec::new(),
            activity_filter: ActivityFilter::All,
            activity_detail: None,
            scan_activity_id: None,
            warning_log: Vec::new(),
            selected_finding: None,
            detail_focus: detail_focus::DetailFocus::default(),
            findings_browser: FindingsBrowser::default(),
            scan_reveal: settings_reveal::PageReveal::default(),
            overview_reveal: settings_reveal::PageReveal::default(),
            findings_scroll: findings_reveal.scroll.clone(),
            findings_reveal,
            findings_header_reveal: settings_reveal::PageReveal::default(),
            cleanup_preview_reveal: settings_reveal::PageReveal::default(),
            cleanup_preview_key: None,
            findings_scroll_revision: 0,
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
            include_hidden: true,
            settings: settings::SettingsState::default(),
            settings_reveal: settings_reveal::PageReveal::default(),
            clear_activity_confirm: None,
        };
        #[cfg(all(feature = "ui-acceptance", not(feature = "mas-sandbox")))]
        let app = acceptance::configure(app);
        app
    }

    /// Current finalized usage snapshot. Does not perform filesystem I/O.
    /// Cleanup operation state invalidates visibility without changing the
    /// P4 executor or its authorization contracts.
    pub fn usage_snapshot(&self) -> Option<&UsageSnapshot> {
        if self.scanning
            || self.scan_failed
            || self.cleanup_execution.running
            || self.cleanup_execution.operation_id.is_some()
            || self.cleanup_execution.rescan_required
        {
            return None;
        }
        let report = self.usage_snapshot.current(self.root_path.as_deref())?;
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        if self.mas.selected_grant() != Some(report.grant) {
            return None;
        }
        Some(report)
    }

    fn root_label(&self) -> String {
        self.root_path
            .as_ref()
            .map(|path| path_text::PathText::new(path).text)
            .unwrap_or_else(|| "尚未选择目录".to_owned())
    }

    fn can_choose_directory(&self) -> bool {
        let idle = !self.scanning
            && !self.choosing_directory
            && !self.cleanup_execution.running
            && !self.settings.busy;
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let idle = idle && !self.background_blocks_work() && !self.cargo_temp.discovering();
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
        if self.scanning || self.cleanup_execution.running {
            return;
        }
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        if self.cargo_temp.discovering() {
            return;
        }
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let changing_mode = self.cargo_temp.has_selection();
        #[cfg(not(all(target_os = "macos", not(feature = "mas-sandbox"))))]
        let changing_mode = false;
        if self.root_path.as_ref() == Some(&path) && !changing_mode {
            return;
        }
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        {
            if let Some(destination) = self.cargo_temp.clear_selected() {
                self.set_cleanup_destination(destination);
            }
            self.invalidate_background_scan();
        }
        self.selected_volume = volume_for_path(&self.volumes, &path);
        self.invalidate_artifact_history();
        self.root_path = Some(path);
        self.reset_report();
        self.status = "已选择目录，可以开始只读扫描".to_owned();
        self.record_activity(
            ActivityKind::ScopeSelected,
            format!("选择扫描目录 · {}", self.root_label()),
            None,
            None,
        );
    }

    fn reset_report(&mut self) {
        self.artifacts.reset_report();
        self.usage_snapshot.invalidate();
        self.usage_browser.clear();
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
        self.scan_activity_id = None;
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
        if self.findings_scroll_revision != self.findings_browser.scroll_revision {
            self.findings_scroll_revision = self.findings_browser.scroll_revision;
            self.findings_reveal.leave();
            self.findings_scroll = gpui_kit::ScrollHandle::new();
            self.findings_reveal.scroll = self.findings_scroll.clone();
        }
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
        (!self.acceptance_fixture || self.acceptance_volume_fixture)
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
        // Only the opt-in acceptance build can supply an in-memory snapshot.
        // Never enumerate host volumes when running the isolated volume fixture.
        let fixture = self.acceptance_volume_fixture.then(|| self.volumes.clone());
        let task = cx.background_spawn(async move {
            (fixture.unwrap_or_else(discover_volumes), SystemTime::now())
        });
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
        if self.acceptance_volume_fixture {
            return if self.volume_snapshot_at.is_some() {
                "合成容量快照 · 已刷新"
            } else {
                "合成容量快照 · 未刷新"
            }
            .to_owned();
        }
        if self.acceptance_real_scan {
            return "验收未读取卷容量".to_owned();
        }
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

    /// 切换清理预览中的发现项选择状态。
    fn toggle_cleanup_item(&mut self, index: usize, cx: &mut Context<Self>) {
        self.update_cleanup_selection(index);
        cx.notify();
    }

    fn update_cleanup_selection(&mut self, index: usize) {
        if self.summary_report() {
            return;
        }
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        if self.background_busy() {
            self.invalidate_background_scan();
            self.status = "已请求停止后台扫描，任务退出后可选择清理候选".into();
            return;
        }
        if self.cleanup_execution.running || index >= self.findings.len() {
            return;
        }
        self.invalidate_cleanup_review();
        if let Some(position) = self.cleanup_selected.iter().position(|item| *item == index) {
            self.cleanup_selected.remove(position);
        } else {
            self.cleanup_selected.push(index);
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
        self.cleanup_execution.cancel_pending();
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
