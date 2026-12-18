//! 仅供 `ui-acceptance` 构建使用的确定性原生视图夹具。
//!
//! 合成报告不访问文件系统；real-tree 仅预选显式提供的临时夹具目录，
//! 仍须由用户点击启动正常扫描任务。所有夹具均不自动扫描、不启用清理操作。

use super::*;
use diskloom_core::{CleanupDisposition, SafetyClass, ScanEvent};

use super::render::NAV_ITEMS;

/// Observe actual rendered layout geometry in an explicit matrix process.
/// This does not change viewport or DPI, and logs only geometry changes.
pub(super) fn trace_matrix_viewport(
    window: &gpui_kit::Window,
    compact: bool,
    scale: super::text_scale::TextScale,
) {
    use std::sync::{Mutex, OnceLock};
    static ENABLED: OnceLock<bool> = OnceLock::new();
    if !*ENABLED.get_or_init(|| {
        std::env::var("DISKLOOM_UI_WINDOW_SIZE")
            .is_ok_and(|value| matches!(value.as_str(), "980x640" | "1160x735" | "1320x850"))
    }) {
        return;
    }
    #[derive(PartialEq, serde::Serialize)]
    struct ViewportObservation {
        width: f32,
        height: f32,
        scale_factor: f32,
        compact: bool,
        text_scale_percent: u16,
        rem_size_px: f32,
    }
    static LAST: Mutex<Option<ViewportObservation>> = Mutex::new(None);
    let viewport = window.viewport_size();
    let current = ViewportObservation {
        width: viewport.width.as_f32(),
        height: viewport.height.as_f32(),
        scale_factor: window.scale_factor(),
        compact,
        text_scale_percent: scale.percent(),
        rem_size_px: window.rem_size().as_f32(),
    };
    let mut last = LAST.lock().expect("matrix viewport trace");
    if last.as_ref() != Some(&current) {
        eprintln!(
            "P7_NATIVE_VIEWPORT {}",
            serde_json::to_string(&current).expect("serialize viewport geometry")
        );
        *last = Some(current);
    }
}

pub(super) fn configure(mut app: DiskloomApp) -> DiskloomApp {
    let Ok(scenario) = std::env::var("DISKLOOM_UI_SCENARIO") else {
        return app;
    };
    // Only the acceptance build recognizes this opt-in. The real worker is
    // started by the normal scan action, never by fixture configuration.
    if scenario == "real-tree" {
        if let Some(path) = std::env::var_os("DISKLOOM_UI_REAL_SCAN_ROOT")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            app.acceptance_fixture = true;
            app.acceptance_real_scan = true;
            app.volumes_loaded = true;
            if std::env::var("DISKLOOM_UI_VOLUME_FIXTURE").is_ok_and(|value| value == "1") {
                configure_volume_fixture(&mut app, &path);
            }
            app.select_root(path);
        }
        return app;
    }
    if !matches!(
        scenario.as_str(),
        "empty"
            | "results"
            | "partial"
            | "cancelled"
            | "error"
            | "completed-empty"
            | "warnings"
            | "tree-results"
            | "tree-partial"
            | "tree-zero"
    ) {
        return app;
    }
    app.acceptance_fixture = true;
    app.volumes = vec![VolumeInfo {
        name: "验收卷".to_owned(),
        filesystem: "fixture".to_owned(),
        mount_point: PathBuf::from("/"),
        total_space: 512 * 1024_u64.pow(3),
        available_space: 256 * 1024_u64.pow(3),
    }];
    app.selected_volume = Some(0);
    app.volumes_loaded = true;
    if scenario != "empty" {
        app.select_root(PathBuf::from("/验收夹具/开发项目"));
    }
    match scenario.as_str() {
        "tree-results" | "tree-partial" | "tree-zero" => configure_tree(&mut app, &scenario),
        "results" | "partial" | "warnings" | "cancelled" => {
            let mut completeness = ScanCompleteness::Complete;
            if scenario != "results" {
                completeness.mark(if scenario == "cancelled" {
                    IncompleteReason::Cancelled
                } else {
                    IncompleteReason::EntryLimit
                });
            }
            for index in 0..30 {
                let category = if index % 2 == 0 {
                    FindingCategory::DependencyInstall
                } else {
                    FindingCategory::GeneratedArtifact
                };
                let directory = if index % 2 == 0 {
                    "node_modules"
                } else {
                    "target"
                };
                app.apply_event(ScanEvent::Finding(Finding {
                    rule_id: if index % 2 == 0 { "node.modules" } else { "rust.target" }.to_owned(),
                    path: PathBuf::from(format!("/验收夹具/开发项目/项目-{index:02}/包含中文空格与很长的无空格路径abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/{directory}")),
                    category,
                    bytes: (index + 1) * 128 * 1024 * 1024,
                    item_count: 128 + index,
                    completeness: if index == 0 { completeness.clone() } else { ScanCompleteness::Complete },
                    confidence: Confidence::High,
                    reason: "同级目录具有项目标记。此报告为原生界面验收夹具。".to_owned(),
                    safety_class: SafetyClass::ReviewRequired,
                    cleanup_disposition: CleanupDisposition::ReportOnly,
                }));
            }
            if scenario == "warnings" {
                for index in 0..30 {
                    app.apply_event(ScanEvent::Warning {
                        path: PathBuf::from(format!("/验收夹具/权限受限目录-{index:02}")),
                        message: "读取权限不足（合成事件）".to_owned(),
                    });
                }
                completeness.mark(IncompleteReason::IoError);
            }
            let event = if scenario == "cancelled" {
                ScanEvent::Cancelled {
                    entries: 4096,
                    findings: 30,
                    completeness,
                }
            } else {
                ScanEvent::Completed {
                    entries: 4096,
                    findings: 30,
                    completeness,
                }
            };
            app.apply_event(event);
            app.cleanup_selected = vec![0, 1];
        }
        "error" => app.finish_scan(Err("扫描根目录不是目录（合成错误）".to_owned())),
        "completed-empty" => app.apply_event(ScanEvent::Completed {
            entries: 12,
            findings: 0,
            completeness: ScanCompleteness::Complete,
        }),
        _ => {}
    }
    if let Ok(page) = std::env::var("DISKLOOM_UI_PAGE")
        && NAV_ITEMS.iter().any(|(key, _, _)| *key == page)
    {
        app.active_page = page;
    }
    app
}

/// Explicit real-tree acceptance only; these two snapshots are display data,
/// not discovered volumes or additional scan/cleanup grants.
fn configure_volume_fixture(app: &mut DiskloomApp, root: &std::path::Path) {
    app.acceptance_volume_fixture = true;
    app.volumes = vec![
        VolumeInfo {
            name: "验收卷 A".to_owned(),
            filesystem: "fixture".to_owned(),
            mount_point: root.to_path_buf(),
            total_space: 512 * 1024_u64.pow(3),
            available_space: 256 * 1024_u64.pow(3),
        },
        VolumeInfo {
            name: "验收卷 B".to_owned(),
            filesystem: "fixture".to_owned(),
            mount_point: root.join("synthetic-volume-b"),
            total_space: 256 * 1024_u64.pow(3),
            available_space: 64 * 1024_u64.pow(3),
        },
    ];
}

/// Synthetic tree fixtures exercise the real immutable snapshot and renderer.
/// They do not invoke scan, authorization, or cleanup.
fn configure_tree(app: &mut DiskloomApp, scenario: &str) {
    use diskloom_core::usage::{TreeLimits, TreeReason, UsageBuilder, UsageKind};
    use std::ffi::OsStr;
    let root = app.root_path.clone().expect("fixture root");
    let mut builder = UsageBuilder::new(&root, 256, TreeLimits::default()).unwrap();
    let id = builder.root_id();
    builder.enumerated(id);
    let mut completeness = ScanCompleteness::Complete;
    let mut findings = 0;
    if scenario == "tree-zero" {
        let empty = builder
            .push(id, OsStr::new("空目录"), UsageKind::Directory, None)
            .unwrap();
        builder.enumerated(empty);
        builder
            .push(id, OsStr::new("零字节文件"), UsageKind::File, Some(0))
            .unwrap();
    } else {
        let mib = 1024_u64 * 1024;
        for (name, weights) in [
            ("开发项目", [360, 120, 80]),
            ("文档", [145, 45, 10]),
            ("媒体", [200, 50, 30]),
            (".cache", [60, 20, 10]),
        ] {
            let dir = builder
                .push(id, OsStr::new(name), UsageKind::Directory, None)
                .unwrap();
            builder.enumerated(dir);
            let nested = builder
                .push(dir, OsStr::new("子目录"), UsageKind::Directory, None)
                .unwrap();
            builder.enumerated(nested);
            for (i, weight) in weights.into_iter().enumerate() {
                let name = format!("文件-{i}");
                builder
                    .push(
                        if i == 0 { dir } else { nested },
                        OsStr::new(&name),
                        UsageKind::File,
                        Some(weight * mib),
                    )
                    .unwrap();
            }
            if name == ".cache" {
                builder.associate(dir, 0);
                findings = 1;
                app.apply_event(ScanEvent::Finding(Finding {
                    rule_id: "fixture.cache".into(),
                    path: root.join(name),
                    category: FindingCategory::ToolCache,
                    bytes: weights.into_iter().sum::<u64>() * mib,
                    item_count: 4,
                    completeness: ScanCompleteness::Complete,
                    confidence: Confidence::High,
                    reason: "合成验收夹具；只用于候选标记。".into(),
                    safety_class: SafetyClass::ReviewRequired,
                    cleanup_disposition: CleanupDisposition::ReportOnly,
                }));
            }
        }
        for i in 0..80 {
            let name = format!("小文件-{i:02}");
            builder
                .push(id, OsStr::new(&name), UsageKind::File, Some(mib))
                .unwrap();
        }
        if scenario == "tree-partial" {
            let unknown = builder
                .push(id, OsStr::new("受限目录"), UsageKind::Directory, None)
                .unwrap();
            builder.mark(unknown, TreeReason::IoError);
            completeness.mark(IncompleteReason::IoError);
        }
    }
    let tree = builder.finish();
    app.apply_event(ScanEvent::Completed {
        entries: (tree.node_count() - 1) as u64,
        findings,
        completeness,
    });
    let report_version = app.usage_snapshot.token().unwrap();
    app.usage_snapshot.commit(
        UsageSnapshot {
            report_version,
            tree: tree.into(),
        },
        Some(&root),
    );
}

#[cfg(test)]
mod tree_tests {
    use super::*;
    #[test]
    fn volume_fixture_refresh_preserves_scan_root_and_selected_volume() {
        let mut app = DiskloomApp::new();
        app.acceptance_fixture = true;
        app.acceptance_real_scan = true;
        app.volumes_loaded = true;
        let root = PathBuf::from("/fixture/tree");
        assert!(!app.can_refresh_volumes());
        configure_volume_fixture(&mut app, &root);
        app.select_root(root.clone());
        assert_eq!(app.selected_volume, Some(0));
        assert!(app.can_cycle_volume());
        assert!(app.can_refresh_volumes());
        assert_eq!(app.volume_snapshot_label(), "合成容量快照 · 未刷新");
        app.selected_volume = Some(1);
        let snapshot = app.volumes.clone();
        app.apply_volume_snapshot(snapshot, SystemTime::now());
        assert_eq!(app.selected_volume, Some(1));
        assert_eq!(app.root_path.as_ref(), Some(&root));
        assert!(app.cleanup_selected.is_empty());
        assert_eq!(app.volume_snapshot_label(), "合成容量快照 · 已刷新");
    }

    #[test]
    fn synthetic_tree_fixtures_keep_candidate_identity_and_zero_partial_distinct() {
        for scenario in ["tree-results", "tree-partial", "tree-zero"] {
            let mut app = DiskloomApp::new();
            app.acceptance_fixture = true;
            app.select_root(PathBuf::from("/fixture/tree"));
            configure_tree(&mut app, scenario);
            let snapshot = app.usage_snapshot().unwrap();
            let tree = &snapshot.tree;
            let root = tree.node(tree.root_id()).unwrap();
            assert_eq!(
                root.completeness().is_complete(),
                scenario != "tree-partial"
            );
            if scenario == "tree-zero" {
                assert_eq!(root.total_bytes(), Some(0));
                assert!(app.findings.is_empty());
            } else {
                let cache = tree
                    .children(tree.root_id())
                    .find(|id| tree.node(*id).unwrap().finding_index() == Some(0))
                    .unwrap();
                assert_eq!(tree.path(cache).unwrap(), app.findings[0].path);
                assert_eq!(
                    tree.node(cache).unwrap().measured_bytes(),
                    u128::from(app.findings[0].bytes)
                );
            }
        }
    }
}
