//! macOS 的定时只读扫描。结果独立保存，用户选择查看后才进入现有报告流程。
use std::time::{Duration, SystemTime};

use diskloom_core::{
    Finding, ScanCompleteness, ScanEvent, ScanRequest,
    usage::{DiskUsageTree, TreeLimits},
};
use diskloom_scanner::{ArtifactScan, ScanControl, scan_artifacts_with_tree};
use gpui_kit::{AppContext as _, Context, Window};
use uuid::Uuid;

use super::{
    DiskloomApp, FrozenLimits, ScanTerminal, UsageSnapshot, completion_status,
    macos_background::{self, BackgroundAction},
    path_text::PathText,
    settings::{Preferences, SavedScope},
    timing::ScanTiming,
};

const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

pub(super) struct BackgroundReport {
    scope: SavedScope,
    findings: Vec<Finding>,
    warnings: Vec<String>,
    warning_count: u64,
    entries: u64,
    completeness: ScanCompleteness,
    tree: Option<DiskUsageTree>,
    count: usize,
    timing: ScanTiming,
    limits: FrozenLimits,
    completed_at: SystemTime,
}

pub(super) struct BackgroundScan {
    attached: bool,
    paused: bool,
    active: Option<ScanControl>,
    generation: Option<Uuid>,
    report: Option<BackgroundReport>,
    status: String,
    quitting: bool,
}

impl Default for BackgroundScan {
    fn default() -> Self {
        Self {
            attached: false,
            paused: false,
            active: None,
            generation: None,
            report: None,
            status: "后台扫描未启用".into(),
            quitting: false,
        }
    }
}

impl DiskloomApp {
    /// 在实际窗口建立后连接一次菜单和定时任务。窗口隐藏时仍保留实体。
    pub fn attach_background(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.background_scan.attached || !macos_background::enabled() {
            return;
        }
        self.background_scan.attached = true;
        let actions = macos_background::install(window, cx);
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            while let Ok(action) = actions.recv().await {
                if this
                    .update(cx, |app, cx| app.background_action(action, handle, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(scan_interval()).await;
                if this
                    .update(cx, |app, cx| app.schedule_background_scan(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        self.update_background_menu();
    }

    fn background_action(
        &mut self,
        action: BackgroundAction,
        handle: gpui_kit::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        if self.background_scan.quitting && action != BackgroundAction::ShowWindow {
            return;
        }
        match action {
            BackgroundAction::ShowWindow | BackgroundAction::ShowResults => {
                if matches!(action, BackgroundAction::ShowResults) {
                    self.show_background_results();
                }
                let _ = handle.update(cx, |_, window, cx| {
                    macos_background::unhide_application();
                    cx.activate(true);
                    window.activate_window();
                });
            }
            BackgroundAction::TogglePause => {
                self.background_scan.paused = !self.background_scan.paused;
                if self.background_scan.paused {
                    self.cancel_background_worker();
                    self.background_scan.status = "后台扫描已暂停".into();
                } else {
                    self.background_scan.status = if self.background_scan.report.is_some() {
                        "后台扫描已恢复，有可查看的结果"
                    } else {
                        "后台扫描已恢复，等待下次扫描"
                    }
                    .into();
                }
            }
            BackgroundAction::Quit => {
                if self.background_scan.quitting {
                    return;
                }
                if self.cleanup_execution.running {
                    self.background_scan.status =
                        "清理或恢复正在运行，请在窗口中等待或取消并核对收据".into();
                    self.status = self.background_scan.status.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        macos_background::unhide_application();
                        cx.activate(true);
                        window.activate_window();
                    });
                    self.update_background_menu();
                    cx.notify();
                    return;
                }
                self.background_scan.quitting = true;
                self.invalidate_background_scan();
                self.background_scan.status = "正在退出，等待扫描任务停止".into();
                self.request_cancel();
                self.wait_for_background_quit(cx);
            }
        }
        self.update_background_menu();
        cx.notify();
    }

    fn wait_for_background_quit(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let ready = this
                    .update(cx, |app, cx| {
                        let ready = app.background_scan.active.is_none()
                            && !app.scanning
                            && !app.cleanup_execution.running;
                        if ready {
                            cx.quit();
                        }
                        ready
                    })
                    .unwrap_or(true);
                if ready {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }

    pub(super) fn background_busy(&self) -> bool {
        self.background_scan.active.is_some()
    }

    pub(super) fn background_blocks_work(&self) -> bool {
        self.background_busy() || self.background_scan.quitting
    }

    pub(super) fn invalidate_background_scan(&mut self) {
        self.cancel_background_worker();
        self.background_scan.report = None;
        self.update_background_menu();
    }

    fn cancel_background_worker(&mut self) {
        self.background_scan.generation = None;
        if let Some(control) = &self.background_scan.active {
            control.cancel();
            self.background_scan.status = "已请求停止后台扫描，等待任务退出".into();
        }
    }

    pub(super) fn background_preferences_changed(&mut self) {
        if !self.background_busy() {
            self.background_scan.status = if self.saved_background_preferences().is_some() {
                "后台扫描已启用，等待下次扫描"
            } else {
                "后台扫描未启用"
            }
            .into();
        }
        self.update_background_menu();
    }

    pub(super) fn set_background_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !self.settings_editable() || (enabled && self.settings.default_scope.is_none()) {
            return;
        }
        self.settings.background_enabled = enabled;
        if !enabled {
            self.invalidate_background_scan();
        }
        cx.notify();
    }

    pub(super) fn background_status(&self) -> &str {
        &self.background_scan.status
    }

    pub(super) fn set_login_start(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !self.settings_editable()
            || macos_background::login_status() == macos_background::LoginStatus::Unavailable
        {
            return;
        }
        self.settings.notice = match macos_background::set_login_enabled(enabled) {
            Ok(status) => format!("登录启动设置 · {}", login_label(status)),
            Err(error) => format!("登录启动设置失败：{error}"),
        };
        cx.notify();
    }

    fn update_background_menu(&self) {
        let enabled = self.saved_background_preferences().is_some();
        macos_background::update_scan_menu(
            &self.background_scan.status,
            enabled,
            self.background_scan.paused,
            self.background_scan.report.is_some(),
        );
    }

    fn saved_background_preferences(&self) -> Option<Preferences> {
        #[cfg(feature = "ui-acceptance")]
        if std::env::var("DISKLOOM_UI_BACKGROUND_SCAN").is_ok_and(|v| v == "1")
            && std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|v| v == "real-tree")
        {
            let root = self.root_path.as_ref()?;
            if std::env::var_os("DISKLOOM_UI_REAL_SCAN_ROOT").as_deref() != Some(root.as_os_str()) {
                return None;
            }
            let preferences = Preferences::draft(
                32,
                200_000,
                true,
                Some(SavedScope::from_path(root).ok()?),
                self.settings.text_scale,
                true,
            );
            return Some(preferences);
        }
        let preferences = &self.settings.saved.as_ref()?.preferences;
        preferences
            .background_scan_enabled
            .then(|| preferences.clone())
    }

    fn schedule_background_scan(&mut self, cx: &mut Context<Self>) {
        let Some(preferences) = self.saved_background_preferences() else {
            return;
        };
        if self.background_scan.paused
            || self.background_scan.quitting
            || self.background_busy()
            || self.scanning
            || self.cargo_temp.discovering()
            || self.choosing_directory
            || self.settings.busy
            || self.cleanup_execution.running
            || self.cleanup_execution.operation_id.is_some()
            || self.cleanup_execution.rescan_required
            || !self.cleanup_selected.is_empty()
            || self.cleanup_review.plan.is_some()
            || self.cleanup_execution.direct.review.is_some()
            || self.cleanup_execution.direct.confirmation.is_some()
            || self.settings_dirty()
        {
            return;
        }
        let Some(scope) = preferences.default_scope.clone() else {
            return;
        };
        if self
            .root_path
            .as_ref()
            .and_then(|root| SavedScope::from_path(root).ok())
            .as_ref()
            != Some(&scope)
        {
            self.background_scan.status = "默认目录与当前目录不同，请重新选择并保存".into();
            self.update_background_menu();
            return;
        }
        let control = ScanControl::new();
        let generation = Uuid::new_v4();
        self.background_scan.active = Some(control.clone());
        self.background_scan.generation = Some(generation);
        self.background_scan.status = "后台只读扫描中，手动扫描、目录选择和清理暂不可用".into();
        self.update_background_menu();
        trace("started", 0);
        let worker_scope = scope.clone();
        let expected_preferences = preferences.clone();
        let worker = cx.background_spawn(async move {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scan_saved_scope(worker_scope, preferences, &control)
            }))
            .unwrap_or_else(|_| Err("后台扫描任务异常退出".into()))
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |app, cx| {
                app.background_scan.active = None;
                if app.background_scan.generation != Some(generation) {
                    app.background_scan.status = if app.background_scan.quitting {
                        "正在退出，等待扫描任务停止"
                    } else if app.background_scan.paused {
                        "后台扫描已暂停"
                    } else if app.saved_background_preferences().is_some() {
                        "后台扫描已停止，等待下次扫描"
                    } else {
                        "后台扫描未启用"
                    }
                    .into();
                    trace("cancelled", 0);
                    app.update_background_menu();
                    cx.notify();
                    return;
                }
                app.background_scan.generation = None;
                match result {
                    Ok(report)
                        if app.saved_background_preferences().as_ref()
                            == Some(&expected_preferences)
                            && !app.settings_dirty()
                            && app
                                .root_path
                                .as_ref()
                                .and_then(|root| SavedScope::from_path(root).ok())
                                .as_ref()
                                == Some(&scope)
                            && !app.background_scan.paused
                            && !app.background_scan.quitting =>
                    {
                        let count = report.count;
                        app.background_scan.status = format!("后台扫描完成，发现 {count} 个候选");
                        app.background_scan.report = (count > 0).then_some(report);
                        app.record_activity(
                            super::ActivityKind::ScanCompleted,
                            format!("后台只读扫描完成 · 候选 {count} 项"),
                            Some(generation),
                            None,
                        );
                        trace("completed", count);
                        if count > 0 {
                            #[cfg(not(feature = "ui-acceptance"))]
                            macos_background::notify_candidates(count);
                            trace("notification_requested", count);
                        }
                    }
                    Ok(_) => {
                        app.background_scan.status = "扫描范围或设置已变化，请等待下次扫描".into();
                        trace("cancelled", 0);
                    }
                    Err(error) => {
                        app.background_scan.status = format!("后台扫描失败：{error}");
                        app.background_scan.report = None;
                        trace("skipped", 0);
                    }
                }
                app.update_background_menu();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn show_background_results(&mut self) {
        if self.scanning
            || self.cargo_temp.discovering()
            || self.background_busy()
            || self.choosing_directory
            || self.settings.busy
            || self.cleanup_execution.running
            || self.cleanup_execution.operation_id.is_some()
            || self.cleanup_execution.rescan_required
            || !self.cleanup_selected.is_empty()
            || self.cleanup_review.plan.is_some()
            || self.cleanup_execution.direct.review.is_some()
            || self.cleanup_execution.direct.confirmation.is_some()
            || self.settings_dirty()
        {
            self.background_scan.status = "请先结束当前操作，再查看后台结果".into();
            return;
        }
        let Some(report) = self.background_scan.report.as_ref() else {
            return;
        };
        if self
            .root_path
            .as_ref()
            .and_then(|root| SavedScope::from_path(root).ok())
            .as_ref()
            != Some(&report.scope)
        {
            self.background_scan.status = "当前目录已变化，请重新设置默认范围".into();
            return;
        }
        let report = self.background_scan.report.take().unwrap();
        if let Some(destination) = self.cargo_temp.clear_selected() {
            self.set_cleanup_destination(destination);
        }
        self.reset_report();
        self.scan_timing = Some(report.timing);
        self.frozen_limits = Some(report.limits);
        self.scan_started = true;
        self.scan_terminal = Some(ScanTerminal::Completed);
        self.entries = report.entries;
        self.findings = report.findings;
        self.selected_finding = (!self.findings.is_empty()).then_some(0);
        self.warning_log = report.warnings;
        self.warnings = report.warning_count;
        self.status = completion_status(
            "后台扫描完成",
            self.findings.len() as u64,
            &report.completeness,
        );
        self.scan_completeness = Some(report.completeness);
        if let Some(root) = self.root_path.as_deref() {
            self.artifacts.begin(ArtifactScan::All, root, report.limits);
            self.complete_artifact_report_at(report.completed_at);
        }
        if let (Some(report_version), Some(tree)) = (self.usage_snapshot.token(), report.tree) {
            self.usage_snapshot.commit(
                UsageSnapshot {
                    report_version,
                    tree: tree.into(),
                },
                self.root_path.as_deref(),
            );
        }
        self.active_page = "findings".into();
        self.background_scan.status = "已打开后台扫描结果".into();
        self.update_background_menu();
    }
}

pub(super) fn login_label(status: macos_background::LoginStatus) -> &'static str {
    use macos_background::LoginStatus;
    match status {
        LoginStatus::Disabled => "未开启",
        LoginStatus::Enabled => "已开启",
        LoginStatus::RequiresApproval => "等待系统批准",
        LoginStatus::Unavailable => "当前应用包不可用",
    }
}

fn scan_interval() -> Duration {
    #[cfg(feature = "ui-acceptance")]
    if std::env::var("DISKLOOM_UI_BACKGROUND_SCAN").is_ok_and(|v| v == "1")
        && std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|v| v == "real-tree")
    {
        return Duration::from_secs(2);
    }
    INTERVAL
}

fn scan_saved_scope(
    scope: SavedScope,
    preferences: Preferences,
    control: &ScanControl,
) -> Result<BackgroundReport, String> {
    let root = scope
        .existing_path()
        .map_err(|_| "已保存目录不可用或已变化".to_owned())?;
    let mut timing = ScanTiming::start();
    let limits = FrozenLimits {
        max_depth: preferences.max_depth,
        max_entries: preferences.max_entries,
        include_hidden: preferences.include_hidden,
    };
    let mut request = ScanRequest::new(vec![root]);
    request.max_depth = preferences.max_depth;
    request.max_entries = preferences.max_entries;
    request.include_hidden = preferences.include_hidden;
    let mut findings = Vec::new();
    let mut warnings = Vec::new();
    let mut warning_count = 0_u64;
    let mut terminal = None;
    let tree = scan_artifacts_with_tree(
        &request,
        control,
        TreeLimits::default(),
        &ArtifactScan::All,
        |event| match event {
            ScanEvent::Finding(finding) => findings.push(finding),
            ScanEvent::Completed {
                entries,
                completeness,
                ..
            } if completeness.is_complete() => {
                terminal = Some((entries, completeness));
            }
            ScanEvent::Warning { path, message } => {
                warning_count = warning_count.saturating_add(1);
                if warnings.len() < 24 {
                    warnings.push(format!("{} · {message}", PathText::new(&path).text));
                }
            }
            _ => {}
        },
    )
    .map_err(|error| error.to_string())?;
    timing.finish();
    let (entries, completeness) =
        terminal.ok_or_else(|| "扫描已取消或报告不完整，请手动扫描核对".to_owned())?;
    let count = findings.len();
    Ok(BackgroundReport {
        scope,
        findings,
        warnings,
        warning_count,
        entries,
        completeness,
        tree,
        count,
        timing,
        limits,
        completed_at: SystemTime::now(),
    })
}

fn trace(stage: &str, count: usize) {
    #[cfg(feature = "ui-acceptance")]
    if super::semantic_button::trace_enabled() {
        eprintln!("P7_BACKGROUND_SCAN stage={stage} count={count}");
    }
    #[cfg(not(feature = "ui-acceptance"))]
    let _ = (stage, count);
}

#[cfg(test)]
#[path = "background_scan_tests.rs"]
mod tests;
