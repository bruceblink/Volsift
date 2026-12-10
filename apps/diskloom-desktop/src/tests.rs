use super::*;
use diskloom_core::{CleanupDisposition, SafetyClass};

fn finding(bytes: u64, completeness: ScanCompleteness) -> Finding {
    Finding {
        rule_id: "rust.target".to_owned(),
        path: PathBuf::from("/fixture/project/target"),
        category: FindingCategory::GeneratedArtifact,
        bytes,
        item_count: 3,
        completeness,
        confidence: Confidence::High,
        reason: "同级目录包含 Cargo.toml".to_owned(),
        safety_class: SafetyClass::ReviewRequired,
        cleanup_disposition: CleanupDisposition::ReportOnly,
    }
}

fn partial(reason: IncompleteReason) -> ScanCompleteness {
    let mut completeness = ScanCompleteness::default();
    completeness.mark(reason);
    completeness
}

#[test]
fn startup_requires_an_explicit_directory_and_picker_blocks_scan_start() {
    let mut app = DiskloomApp::new();
    assert!(app.root_path.is_none());
    assert!(app.prepare_scan().is_none());
    assert!(!app.scanning);
    app.select_root(PathBuf::from("/fixture/project"));
    app.choosing_directory = true;
    assert!(!app.can_choose_directory());
    assert!(app.prepare_scan().is_none());
    app.choosing_directory = false;
    assert!(app.can_start_scan());
    assert!(app.prepare_scan().is_some());
    assert!(
        app.prepare_scan().is_none(),
        "a second worker must not start"
    );
}

#[test]
fn changing_directory_invalidates_report_and_cleanup_selection_together() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/a"));
    app.apply_event(ScanEvent::Finding(finding(
        1_024,
        ScanCompleteness::Complete,
    )));
    app.apply_event(ScanEvent::Warning {
        path: PathBuf::from("/fixture/a/private"),
        message: "denied".to_owned(),
    });
    app.apply_event(ScanEvent::Completed {
        entries: 7,
        findings: 1,
        completeness: partial(IncompleteReason::IoError),
    });
    app.update_cleanup_selection(0);
    app.select_root(PathBuf::from("/fixture/b"));
    assert!(app.findings.is_empty());
    assert!(app.cleanup_selected.is_empty());
    assert!(app.selected_finding.is_none());
    assert!(app.scan_completeness.is_none());
    assert_eq!((app.entries, app.warnings), (0, 0));
    assert!(app.warning_log.is_empty());
    assert!(app.empty_findings_message().contains("尚未扫描"));
    assert!(
        !app.activity.is_empty(),
        "changing scope must preserve the audit history"
    );
}

#[test]
fn active_scan_freezes_scope_and_captures_limits() {
    let mut app = DiskloomApp::new();
    let original = PathBuf::from("/fixture/研究目录");
    app.select_root(original.clone());
    app.scan_depth = 7;
    app.scan_entry_limit = 10_000;
    let (request, _) = app.prepare_scan().unwrap();
    app.select_root(PathBuf::from("/fixture/other"));
    app.scan_depth = 30;
    assert_eq!(app.root_path.as_ref(), Some(&original));
    assert_eq!(request.roots, vec![original]);
    assert_eq!((request.max_depth, request.max_entries), (7, 10_000));
}

#[test]
fn queued_progress_cannot_overwrite_cancellation_and_partial_results_survive() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    assert!(app.request_cancel());
    assert!(!app.request_cancel());
    app.apply_event(ScanEvent::Progress {
        entries: 128,
        findings: 1,
    });
    app.apply_event(ScanEvent::Finding(finding(
        512,
        partial(IncompleteReason::Cancelled),
    )));
    assert_eq!(app.status, "正在取消扫描");
    assert_eq!(app.entries, 128);
    app.apply_event(ScanEvent::Cancelled {
        entries: 129,
        findings: 1,
        completeness: partial(IncompleteReason::Cancelled),
    });
    app.finish_scan(Ok(()));
    assert!(!app.scanning);
    assert!(app.scan_control.is_none());
    assert_eq!(app.findings.len(), 1);
    assert!(app.status.contains("扫描已取消"));
    assert_eq!(
        app.scan_completeness,
        Some(partial(IncompleteReason::Cancelled))
    );
    assert!(app.can_start_scan());
}

#[test]
fn completion_already_received_cannot_be_overwritten_by_late_cancel() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    app.apply_event(ScanEvent::Completed {
        entries: 12,
        findings: 0,
        completeness: ScanCompleteness::Complete,
    });
    let completed = app.status.clone();
    assert!(!app.request_cancel());
    assert_eq!(app.status, completed);
    app.finish_scan(Ok(()));
    assert!(app.empty_findings_message().contains("已完成，未发现"));
}

#[test]
fn errors_are_visible_and_a_retry_resets_failed_state() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/missing"));
    app.prepare_scan().unwrap();
    app.finish_scan(Err("扫描根目录不是目录".to_owned()));
    assert!(app.scan_failed);
    assert!(app.status.contains("扫描失败"));
    assert!(app.empty_findings_message().contains("扫描失败"));
    assert!(app.can_start_scan());
    app.prepare_scan().unwrap();
    assert!(!app.scan_failed);
    assert!(app.scan_completeness.is_none());
}

#[test]
fn clearing_history_cannot_erase_current_report_warnings_or_state() {
    let mut app = DiskloomApp::new();
    app.apply_event(ScanEvent::Warning {
        path: PathBuf::from("/fixture/private"),
        message: "denied".to_owned(),
    });
    app.apply_event(ScanEvent::Completed {
        entries: 18,
        findings: 0,
        completeness: partial(IncompleteReason::IoError),
    });
    let status = app.status.clone();
    app.request_clear_activity();
    app.clear_activity_history();
    assert!(app.activity.is_empty());
    assert!(app.clear_activity_confirm.is_none());
    assert_eq!(app.warnings, 1);
    assert_eq!(app.warning_log.len(), 1);
    assert_eq!(app.status, status);
    assert_eq!(
        app.scan_completeness,
        Some(partial(IncompleteReason::IoError))
    );
}

#[test]
fn cleanup_selection_rejects_stale_indices_and_totals_mark_partial_measurements() {
    let mut app = DiskloomApp::new();
    app.findings
        .push(finding(u64::MAX, ScanCompleteness::Complete));
    app.findings
        .push(finding(1, partial(IncompleteReason::DepthLimit)));
    app.update_cleanup_selection(0);
    app.update_cleanup_selection(1);
    app.update_cleanup_selection(99);
    let assessment = app.cleanup_assessment();
    assert_eq!(assessment.selected_count, 2);
    assert_eq!(assessment.logical_bytes, u128::from(u64::MAX) + 1);
    assert_eq!(assessment.partial_count, 1);
    assert!(!assessment.can_confirm());
    app.update_cleanup_selection(0);
    let assessment = app.cleanup_assessment();
    assert_eq!(
        (
            assessment.selected_count,
            assessment.logical_bytes,
            assessment.partial_count
        ),
        (1, 1, 1)
    );
    app.update_cleanup_selection(1);
    let assessment = app.cleanup_assessment();
    assert_eq!(
        (
            assessment.selected_count,
            assessment.logical_bytes,
            assessment.partial_count
        ),
        (0, 0, 0)
    );
}

#[test]
fn partial_completion_and_empty_state_explain_incomplete_reason() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.apply_event(ScanEvent::Completed {
        entries: 200_000,
        findings: 0,
        completeness: partial(IncompleteReason::EntryLimit),
    });
    assert!(app.status.contains("部分路径跳过"));
    assert!(app.status.contains("目录项达到上限"));
    assert!(app.empty_findings_message().contains("统计不完整"));
    assert!(
        completeness_label(&partial(IncompleteReason::DepthLimit)).contains("目录深度达到上限")
    );
}

#[test]
fn activity_and_warning_history_stay_bounded_without_losing_total_warning_count() {
    let mut app = DiskloomApp::new();
    for index in 0..30 {
        app.apply_event(ScanEvent::Warning {
            path: PathBuf::from(format!("/fixture/{index}")),
            message: "denied".to_owned(),
        });
    }
    assert_eq!(app.activity.len(), 24);
    assert_eq!(app.warning_log.len(), 24);
    assert_eq!(app.warnings, 30);
    assert!(app.activity[0].message.contains("/fixture/6"));
}

#[cfg(unix)]
#[test]
fn non_unicode_directory_survives_into_the_scan_request() {
    use std::os::unix::ffi::OsStringExt;
    let mut app = DiskloomApp::new();
    let path = PathBuf::from(std::ffi::OsString::from_vec(
        b"/fixture/project-\xff".to_vec(),
    ));
    app.select_root(path.clone());
    let (request, _) = app.prepare_scan().unwrap();
    assert_eq!(request.roots, vec![path]);
}

#[test]
fn dropping_the_window_requests_worker_cancellation() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/does-not-need-to-exist"));
    let (request, control) = app.prepare_scan().unwrap();
    drop(app);
    let mut cancelled = false;
    // A cancelled scanner exits before touching its root; no private control internals are needed.
    scan(&request, &control, |event| {
        if matches!(event, ScanEvent::Cancelled { .. }) {
            cancelled = true;
        }
    })
    .unwrap();
    assert!(cancelled);
}

#[test]
fn refreshing_capacity_preserves_the_report_and_clears_removed_mount_selection() {
    let mut app = DiskloomApp::new();
    let mount = PathBuf::from("/fixture");
    let root = mount.join("project");
    let disk = VolumeInfo {
        name: "fixture".to_owned(),
        filesystem: "test".to_owned(),
        mount_point: mount,
        total_space: 100,
        available_space: 50,
    };
    app.apply_volume_snapshot(vec![disk.clone()], SystemTime::UNIX_EPOCH);
    app.select_root(root.clone());
    app.prepare_scan().unwrap();
    app.apply_event(ScanEvent::Finding(finding(10, ScanCompleteness::Complete)));
    app.apply_event(ScanEvent::Completed {
        entries: 3,
        findings: 1,
        completeness: ScanCompleteness::Complete,
    });
    app.finish_scan(Ok(()));
    app.update_cleanup_selection(0);
    let timing = app.scan_timing_labels();
    let sampled_at = SystemTime::UNIX_EPOCH + Duration::from_secs(60);
    let mut new_disk = disk.clone();
    new_disk.available_space = 40;
    app.apply_volume_snapshot(vec![new_disk], sampled_at);
    assert_eq!(app.selected_volume, Some(0));
    assert_eq!(app.volumes[0].available_space, 40);
    assert_eq!(app.volume_snapshot_at, Some(sampled_at));
    assert_eq!(app.root_path, Some(root.clone()));
    assert_eq!(app.findings.len(), 1);
    assert_eq!(app.cleanup_selected, vec![0]);
    assert_eq!(app.scan_timing_labels(), timing);
    app.apply_volume_snapshot(Vec::new(), sampled_at);
    assert_eq!(app.selected_volume, None);
    assert_eq!(app.root_path, Some(root));
    assert_eq!(app.findings.len(), 1);
    assert!(app.volume_snapshot_label().contains("未取得可用卷容量"));
}

#[test]
fn task_timing_stops_only_on_worker_exit_and_resets_with_the_report() {
    let mut app = DiskloomApp::new();
    assert!(app.scan_timing.is_none());
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    assert!(app.scan_timing.as_ref().unwrap().is_running());
    app.apply_event(ScanEvent::Completed {
        entries: 4,
        findings: 0,
        completeness: ScanCompleteness::Complete,
    });
    assert!(app.scan_timing.as_ref().unwrap().is_running());
    app.finish_scan(Ok(()));
    assert!(!app.scan_timing.as_ref().unwrap().is_running());
    assert_eq!(app.scan_timing_labels().len(), 3);
    app.prepare_scan().unwrap();
    assert!(app.scan_timing.as_ref().unwrap().is_running());
    app.finish_scan(Err("fixture failure".to_owned()));
    assert!(!app.scan_timing.as_ref().unwrap().is_running());
    app.select_root(PathBuf::from("/fixture/next"));
    assert!(app.scan_timing.is_none());
}

#[test]
fn cancel_does_not_finish_the_clock_until_the_worker_has_exited() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    assert!(app.request_cancel());
    app.apply_event(ScanEvent::Cancelled {
        entries: 1,
        findings: 0,
        completeness: partial(IncompleteReason::Cancelled),
    });
    assert!(app.scan_timing.as_ref().unwrap().is_running());
    app.finish_scan(Ok(()));
    assert!(!app.scan_timing.as_ref().unwrap().is_running());
}

#[test]
fn overview_detail_uses_the_original_report_index_and_rejects_stale_indices() {
    let mut app = DiskloomApp::new();
    let mut small = finding(10, ScanCompleteness::Complete);
    small.path = PathBuf::from("/fixture/project/a/target");
    let mut large = finding(900, ScanCompleteness::Complete);
    large.path = PathBuf::from("/fixture/project/b/target");
    app.apply_event(ScanEvent::Finding(small.clone()));
    app.apply_event(ScanEvent::Finding(large.clone()));
    let overview = crate::overview::OverviewSummary::from_findings(&app.findings);
    assert_eq!(overview.top_indices, vec![1, 0]);
    assert_eq!(
        app.select_finding_for_detail(overview.top_indices[0]),
        Some(large)
    );
    assert_eq!(app.selected_finding, Some(1));
    assert_eq!(app.select_finding_for_detail(99), None);
    assert_eq!(app.selected_finding, Some(1));
    app.reset_report();
    assert!(app.select_finding_for_detail(1).is_none());
    assert!(app.selected_finding.is_none());
}

#[test]
fn deferred_detail_revalidates_report_page_selection_and_original_finding() {
    let mut app = DiskloomApp::new();
    let original = finding(100, ScanCompleteness::Complete);
    app.active_page = "findings".to_owned();
    app.apply_event(ScanEvent::Finding(original.clone()));
    app.select_finding_for_detail(0).unwrap();
    let revision = app.usage_snapshot.token().unwrap();
    assert!(app.finding_detail_request_is_current(revision, "findings", 0, &original));

    app.active_page = "overview".to_owned();
    assert!(!app.finding_detail_request_is_current(revision, "findings", 0, &original));
    app.active_page = "findings".to_owned();
    app.selected_finding = None;
    assert!(!app.finding_detail_request_is_current(revision, "findings", 0, &original));
    app.select_finding_for_detail(0).unwrap();
    app.findings[0].bytes += 1;
    assert!(!app.finding_detail_request_is_current(revision, "findings", 0, &original));

    app.reset_report();
    app.apply_event(ScanEvent::Finding(original.clone()));
    app.select_finding_for_detail(0).unwrap();
    assert!(!app.finding_detail_request_is_current(revision, "findings", 0, &original));
    assert!(app.finding_detail_request_is_current(
        app.usage_snapshot.token().unwrap(),
        "findings",
        0,
        &original,
    ));
}

#[cfg(unix)]
#[test]
fn overview_root_label_preserves_non_unicode_path_bytes() {
    use std::os::unix::ffi::OsStringExt;
    let mut app = DiskloomApp::new();
    let path = PathBuf::from(std::ffi::OsString::from_vec(b"/fixture/\xff".to_vec()));
    app.select_root(path.clone());
    assert_eq!(app.root_path, Some(path));
    assert_eq!(app.root_label(), "unix-bytes-hex:2f666978747572652fff");
}

#[test]
fn scan_phase_tracks_admission_events_and_worker_exit() {
    let mut app = DiskloomApp::new();
    assert_eq!(app.scan_phase(), ScanPhase::AwaitingDirectory);
    app.choosing_directory = true;
    assert_eq!(app.scan_phase(), ScanPhase::ChoosingDirectory);
    app.choosing_directory = false;
    let root = PathBuf::from("/fixture/project");
    app.select_root(root.clone());
    assert_eq!(app.scan_phase(), ScanPhase::Ready);
    app.scan_depth = 9;
    app.scan_entry_limit = 10_000;
    app.prepare_scan().unwrap();
    assert_eq!(app.scan_phase(), ScanPhase::Starting);
    assert!(app.can_request_cancel());
    app.scan_depth = 20;
    app.scan_entry_limit = 99_999;
    assert_eq!(
        app.frozen_limits,
        Some(FrozenLimits {
            include_hidden: true,
            max_depth: 9,
            max_entries: 10_000
        })
    );
    assert!(app.scan_limits_label().contains("10000"));
    app.apply_event(ScanEvent::Started { root });
    assert_eq!(app.scan_phase(), ScanPhase::Reading);
    app.apply_event(ScanEvent::Completed {
        entries: 12,
        findings: 0,
        completeness: ScanCompleteness::Complete,
    });
    assert_eq!(app.scan_phase(), ScanPhase::Draining);
    assert!(!app.can_request_cancel());
    assert!(!app.can_start_scan());
    assert_eq!(app.scan_cancel_label(), "等待任务退出…");
    app.finish_scan(Ok(()));
    assert_eq!(app.scan_phase(), ScanPhase::Completed);
    assert_eq!(app.scan_start_label(), "重新只读扫描");
    assert!(app.can_start_scan());
    app.prepare_scan().unwrap();
    assert_eq!(app.scan_phase(), ScanPhase::Starting);
    assert_eq!(
        app.frozen_limits,
        Some(FrozenLimits {
            include_hidden: true,
            max_depth: 20,
            max_entries: 99_999
        })
    );
}

#[test]
fn actual_scanner_cancel_on_started_waits_for_exit_then_allows_manual_retry() {
    // A real scanner, not a simulated terminal event. Cancel on Started so
    // enumeration never reads any files in this working directory.
    let mut app = DiskloomApp::new();
    app.select_root(std::env::current_dir().unwrap());
    let (request, control) = app.prepare_scan().unwrap();
    let result = scan(&request, &control, |event| {
        let started = matches!(&event, ScanEvent::Started { .. });
        app.apply_event(event);
        if started {
            assert_eq!(app.scan_phase(), ScanPhase::Reading);
            assert!(app.request_cancel());
            assert_eq!(app.scan_phase(), ScanPhase::Cancelling);
        }
    });
    assert!(result.is_ok());
    assert_eq!(app.scan_phase(), ScanPhase::Draining);
    assert_eq!(app.entries, 0);
    assert!(app.findings.is_empty());
    app.finish_scan(Ok(()));
    assert_eq!(app.scan_phase(), ScanPhase::Cancelled);
    assert_eq!(
        app.scan_completeness,
        Some(partial(IncompleteReason::Cancelled))
    );
    assert!(app.can_start_scan());
    assert!(!app.scanning);
}

#[test]
fn actual_invalid_root_fails_and_retry_clears_task_metadata() {
    let mut app = DiskloomApp::new();
    // The running executable is a file, never a valid scan root.
    app.select_root(std::env::current_exe().unwrap());
    let (request, control) = app.prepare_scan().unwrap();
    let result = scan(&request, &control, |event| app.apply_event(event));
    assert!(result.is_err());
    app.finish_scan(result.map_err(|error| error.to_string()));
    assert_eq!(app.scan_phase(), ScanPhase::Failed);
    assert_eq!(app.scan_start_label(), "重新只读扫描");
    assert!(!app.can_request_cancel());
    assert!(app.scan_completeness.is_none());
    assert!(app.can_start_scan());
    app.select_root(std::env::current_dir().unwrap());
    assert_eq!(app.scan_phase(), ScanPhase::Ready);
    assert!(app.frozen_limits.is_none());
    assert!(app.scan_terminal.is_none());
    assert!(!app.scan_failed);
}

#[test]
fn terminal_events_cannot_be_overwritten_and_worker_failure_is_authoritative() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    app.apply_event(ScanEvent::Completed {
        entries: 5,
        findings: 0,
        completeness: ScanCompleteness::Complete,
    });
    let status = app.status.clone();
    app.apply_event(ScanEvent::Progress {
        entries: 999,
        findings: 99,
    });
    app.apply_event(ScanEvent::Finding(finding(10, ScanCompleteness::Complete)));
    app.apply_event(ScanEvent::Warning {
        path: PathBuf::from("/fixture/late"),
        message: "late".to_owned(),
    });
    assert_eq!(app.entries, 5);
    assert!(app.findings.is_empty());
    assert_eq!(app.warnings, 0);
    assert_eq!(app.status, status);
    app.finish_scan(Err("worker failure".to_owned()));
    assert_eq!(app.scan_phase(), ScanPhase::Failed);
    assert!(app.scan_completeness.is_none());
    assert!(app.can_start_scan());
}

#[test]
fn successful_worker_without_terminal_event_is_not_a_complete_report() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    app.finish_scan(Ok(()));
    assert_eq!(app.scan_phase(), ScanPhase::Failed);
    assert!(app.status.contains("没有返回终止事件"));
    assert!(app.scan_completeness.is_none());
}

#[test]
fn partial_completion_and_cancelled_event_have_distinct_outcomes() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.prepare_scan().unwrap();
    app.apply_event(ScanEvent::Completed {
        entries: 100,
        findings: 0,
        completeness: partial(IncompleteReason::IoError),
    });
    app.finish_scan(Ok(()));
    assert_eq!(app.scan_phase(), ScanPhase::Partial);
    app.prepare_scan().unwrap();
    app.apply_event(ScanEvent::Cancelled {
        entries: 1,
        findings: 0,
        completeness: ScanCompleteness::Complete,
    });
    app.finish_scan(Ok(()));
    assert_eq!(app.scan_phase(), ScanPhase::Cancelled);
    assert_eq!(
        app.scan_completeness,
        Some(partial(IncompleteReason::Cancelled))
    );
}

#[cfg(unix)]
#[test]
fn scan_warning_preserves_native_path_and_latest_three_are_ordered() {
    use std::os::unix::ffi::OsStringExt;
    let mut app = DiskloomApp::new();
    for i in 0..29 {
        app.apply_event(ScanEvent::Warning {
            path: PathBuf::from(format!("/fixture/{i}")),
            message: "denied".to_owned(),
        });
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(b"/fixture/\xff".to_vec()));
    app.apply_event(ScanEvent::Warning {
        path,
        message: "denied".to_owned(),
    });
    assert_eq!(app.warnings, 30);
    assert_eq!(app.warning_log.len(), 24);
    let recent: Vec<_> = app.warning_log.iter().rev().take(3).collect();
    assert!(recent[0].contains("unix-bytes-hex:2f666978747572652fff"));
    assert!(recent[1].contains("/fixture/28"));
    assert!(recent[2].contains("/fixture/27"));
    app.clear_activity_history();
    assert_eq!(app.warning_log.len(), 24);
    assert_eq!(app.warnings, 30);
}

#[test]
fn filtered_detail_and_preview_keep_original_report_identity() {
    let mut app = DiskloomApp::new();
    let mut a = finding(20, ScanCompleteness::Complete);
    a.path = PathBuf::from("/fixture/a/target");
    let mut b = finding(40, ScanCompleteness::Complete);
    b.path = PathBuf::from("/fixture/b/target");
    app.apply_event(ScanEvent::Finding(a.clone()));
    app.apply_event(ScanEvent::Finding(b.clone()));
    app.refresh_findings_view();
    assert_eq!(app.findings_browser.page_indices(), &[1, 0]);
    assert_eq!(app.select_finding_for_detail(1), Some(b));
    app.update_cleanup_selection(1);
    app.findings_browser.set_query("/fixture/a");
    app.refresh_findings_view();
    assert_eq!(app.findings_browser.page_indices(), &[0]);
    assert_eq!(app.selected_finding, None);
    assert_eq!(app.cleanup_selected, vec![1]);
    assert_eq!(app.select_finding_for_detail(0), Some(a));
    app.update_cleanup_selection(0);
    assert_eq!(app.cleanup_selected, vec![1, 0]);
    app.reset_report();
    app.refresh_findings_view();
    assert_eq!(app.findings_browser.match_count(), 0);
    assert!(app.findings_browser.filter().query.is_empty());
    assert!(app.cleanup_selected.is_empty());
    assert!(app.selected_finding.is_none());
}

#[test]
fn changing_findings_page_clears_hidden_detail_without_changing_preview() {
    use crate::findings_browser::PAGE_SIZE;
    let mut app = DiskloomApp::new();
    for i in 0..(PAGE_SIZE + 1) {
        let mut item = finding(i as u64, ScanCompleteness::Complete);
        item.path = PathBuf::from(format!("/fixture/project-{i}/target"));
        app.apply_event(ScanEvent::Finding(item));
    }
    app.refresh_findings_view();
    let first = app.findings_browser.page_indices()[0];
    app.select_finding_for_detail(first).unwrap();
    app.update_cleanup_selection(first);
    app.findings_browser.move_page(1);
    app.refresh_findings_view();
    assert_eq!(app.findings_browser.page_indices(), &[0]);
    assert!(app.selected_finding.is_none());
    assert_eq!(app.cleanup_selected, vec![first]);
    app.reset_findings_browser();
    app.refresh_findings_view();
    assert_eq!(app.findings_browser.page_number(), 1);
    assert_eq!(app.cleanup_selected, vec![first]);
}

#[test]
fn activity_scan_records_actual_exit_and_superseding_worker_failure() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/root"));
    app.prepare_scan().unwrap();
    let first = app.scan_activity_id.unwrap();
    app.apply_event(ScanEvent::Started {
        root: PathBuf::from("/fixture/root"),
    });
    app.apply_event(ScanEvent::Completed {
        entries: 7,
        findings: 0,
        completeness: ScanCompleteness::Complete,
    });
    assert!(
        !app.activity
            .iter()
            .any(|entry| entry.kind == ActivityKind::ScanCompleted)
    );
    app.finish_scan(Err("worker error".into()));
    let event = app.activity.last().unwrap();
    assert_eq!(event.kind, ActivityKind::ScanFailed);
    assert_eq!(event.task, Some(first));
    assert!(event.message.contains("worker error"));
    assert!(
        !app.activity
            .iter()
            .any(|entry| entry.kind == ActivityKind::ScanCompleted)
    );
    app.prepare_scan().unwrap();
    let second = app.scan_activity_id.unwrap();
    assert_ne!(first, second);
    app.apply_event(ScanEvent::Completed {
        entries: 9,
        findings: 0,
        completeness: partial(IncompleteReason::DepthLimit),
    });
    app.finish_scan(Ok(()));
    let event = app.activity.last().unwrap();
    assert_eq!(event.kind, ActivityKind::ScanPartial);
    assert_eq!(event.task, Some(second));
    assert!(event.message.contains("已检查 9 项"));
    assert!(event.message.contains("任务结束"));
}

#[test]
fn activity_filters_and_detail_ids_do_not_change_report_or_select_evicted_event() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/root"));
    let first = app.activity[0].id;
    app.show_activity_detail(first);
    assert_eq!(app.activity_detail, Some(first));
    app.set_activity_filter(ActivityFilter::Warning);
    app.show_activity_detail(first);
    assert!(app.activity_detail.is_none());
    app.apply_event(ScanEvent::Warning {
        path: PathBuf::from("/fixture/private"),
        message: "denied".into(),
    });
    let warning = app.activity.last().unwrap().id;
    app.show_activity_detail(warning);
    assert_eq!(app.activity_detail, Some(warning));
    for i in 0..ACTIVITY_LIMIT {
        app.apply_event(ScanEvent::Warning {
            path: PathBuf::from(format!("/fixture/{i}")),
            message: "denied".into(),
        });
    }
    assert!(app.activity_detail.is_none());
    app.show_activity_detail(warning);
    assert!(app.activity_detail.is_none());
    assert_eq!(app.activity.len(), ACTIVITY_LIMIT);
    assert_eq!(app.warnings, (ACTIVITY_LIMIT + 1) as u64);
    assert_eq!(
        app.root_path.as_deref(),
        Some(std::path::Path::new("/fixture/root"))
    );
}

#[test]
fn activity_clear_requires_live_confirmation_and_does_not_remove_new_events() {
    let mut app = DiskloomApp::new();
    app.active_page = "activity".to_owned();
    app.select_root(PathBuf::from("/fixture/root"));
    app.request_clear_activity();
    let expired = app.clear_activity_confirm.unwrap();
    app.apply_event(ScanEvent::Warning {
        path: PathBuf::from("/fixture/private"),
        message: "denied".into(),
    });
    app.confirm_clear_activity(expired);
    assert_eq!(app.activity.len(), 2);
    app.request_clear_activity();
    let current = app.clear_activity_confirm.unwrap();
    app.confirm_clear_activity(expired);
    assert_eq!(app.activity.len(), 2);
    app.active_page = "cleanup".to_owned();
    app.confirm_clear_activity(current);
    assert_eq!(app.activity.len(), 2);
    app.active_page = "activity".to_owned();
    app.request_clear_activity();
    let current = app.clear_activity_confirm.unwrap();
    app.confirm_clear_activity(current);
    assert!(app.activity.is_empty());
    assert_eq!(app.warnings, 1);
    assert_eq!(app.warning_log.len(), 1);
    app.request_clear_activity();
    assert!(app.clear_activity_confirm.is_none());
}

#[test]
fn hidden_policy_is_frozen_at_admission_and_partial_report_cannot_clear() {
    let mut app = DiskloomApp::new();
    app.select_root(PathBuf::from("/fixture/project"));
    app.set_hidden_policy(false);
    let (request, _) = app.prepare_scan().unwrap();
    assert!(!request.include_hidden);
    assert!(!app.frozen_limits.unwrap().include_hidden);
    app.set_hidden_policy(true);
    assert!(!app.include_hidden);
    assert!(!app.settings_editable());
    app.apply_event(ScanEvent::Finding(finding(
        20,
        partial(IncompleteReason::HiddenDirectoryExcluded),
    )));
    app.apply_event(ScanEvent::Completed {
        entries: 4,
        findings: 1,
        completeness: partial(IncompleteReason::HiddenDirectoryExcluded),
    });
    app.finish_scan(Ok(()));
    app.update_cleanup_selection(0);
    assert!(!app.cleanup_assessment().can_confirm());
    assert!(app.scan_limits_label().contains("排除隐藏子目录"));
    app.set_hidden_policy(true);
    assert!(app.include_hidden);
    assert!(!app.cleanup_assessment().can_confirm());
    let (next, _) = app.prepare_scan().unwrap();
    assert!(next.include_hidden);
    assert!(app.frozen_limits.unwrap().include_hidden);
}
