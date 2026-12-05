//! 仅供 `ui-acceptance` 构建使用的确定性原生视图夹具。
//!
//! 夹具不访问文件系统、不自动扫描、不启用清理操作。截图必须注明合成状态。

use super::*;
use diskloom_core::{CleanupDisposition, SafetyClass, ScanEvent};

use super::render::NAV_ITEMS;

pub(super) fn configure(mut app: DiskloomApp) -> DiskloomApp {
    let Ok(scenario) = std::env::var("DISKLOOM_UI_SCENARIO") else {
        return app;
    };
    if !matches!(
        scenario.as_str(),
        "empty" | "results" | "partial" | "cancelled" | "error" | "completed-empty" | "warnings"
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
