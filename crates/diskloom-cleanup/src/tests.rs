use super::*;
use diskloom_core::{
    CleanupDisposition, Confidence, Finding, FindingCategory, SafetyClass, ScanCompleteness,
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

fn fixture() -> (TempDir, PathBuf, PathBuf) {
    let directory = tempfile::tempdir().expect("fixture directory");
    let root = directory.path().join("selected-root");
    let quarantine = directory.path().join("quarantine");
    fs::create_dir(&root).expect("root");
    fs::create_dir(&quarantine).expect("quarantine");
    (directory, root, quarantine)
}

fn finding(path: PathBuf, bytes: u64) -> Finding {
    Finding {
        rule_id: "fixture.cleanup".to_owned(),
        path,
        category: FindingCategory::GeneratedArtifact,
        bytes,
        item_count: 1,
        completeness: ScanCompleteness::Complete,
        confidence: Confidence::High,
        reason: "临时执行器测试目录".to_owned(),
        safety_class: SafetyClass::ReviewRequired,
        cleanup_disposition: CleanupDisposition::ReportOnly,
    }
}

fn plan(root: &Path, path: PathBuf, revision: u64) -> CleanupPlan {
    CleanupPlan::build(
        Some(root),
        revision,
        diskloom_core::cleanup::CleanupReportState::Complete,
        &[finding(path, 4)],
        &[0],
        diskloom_core::cleanup::CleanupDestination::Quarantine,
    )
    .expect("valid cleanup plan")
}

#[test]
fn moves_directory_and_persists_completed_receipt() {
    let (_directory, root, quarantine) = fixture();
    let source = root.join("target");
    fs::create_dir(&source).expect("source");
    fs::write(source.join("artifact.bin"), b"data").expect("artifact");
    let plan = plan(&root, source.clone(), 11);
    let confirmed = CleanupExecutor::confirm(
        &plan,
        WriteGrant::confirm(&root).expect("write grant"),
        CleanupTarget::Quarantine(quarantine),
    )
    .expect("execution confirmation");
    let store = MemoryReceiptStore::default();
    let report =
        CleanupExecutor::execute(confirmed, &store, &CancellationToken::new()).expect("execution");

    assert_eq!(report.moved, 1);
    assert_eq!(report.failed, 0);
    assert!(!source.exists());
    assert_eq!(report.receipt().state(), OperationState::Completed);
    assert_eq!(report.receipt().report_revision(), 11);
    let entry = report.receipt().entries().next().expect("receipt entry");
    assert_eq!(entry.state(), EntryState::Moved);
    assert_eq!(entry.source(), source);
    assert!(entry.destination().join("artifact.bin").is_file());
    assert_eq!(
        store
            .load(report.receipt().operation_id())
            .unwrap()
            .unwrap()
            .state(),
        OperationState::Completed
    );
}

#[test]
fn recovery_restores_moved_directory_after_confirmation() {
    let (_directory, root, quarantine) = fixture();
    let source = root.join("target");
    fs::create_dir(&source).expect("source");
    fs::write(source.join("artifact.bin"), b"data").expect("artifact");
    let confirmed = CleanupExecutor::confirm(
        &plan(&root, source.clone(), 12),
        WriteGrant::confirm(&root).expect("write grant"),
        CleanupTarget::Quarantine(quarantine),
    )
    .expect("execution confirmation");
    let store = MemoryReceiptStore::default();
    let operation =
        CleanupExecutor::execute(confirmed, &store, &CancellationToken::new()).expect("execution");
    let recovery = CleanupExecutor::recover(
        &store,
        operation.receipt().operation_id(),
        WriteGrant::confirm(&root).expect("write grant"),
        &CancellationToken::new(),
    )
    .expect("recovery");

    assert_eq!(recovery.restored, 1);
    assert_eq!(recovery.failed, 0);
    assert_eq!(recovery.receipt().state(), OperationState::Restored);
    assert!(source.join("artifact.bin").is_file());
    assert_eq!(
        recovery.receipt().entries().next().unwrap().state(),
        EntryState::Restored
    );
}

#[test]
fn changed_source_identity_is_rejected_before_move() {
    let (_directory, root, quarantine) = fixture();
    let source = root.join("target");
    fs::create_dir(&source).expect("source");
    let confirmed = CleanupExecutor::confirm(
        &plan(&root, source.clone(), 13),
        WriteGrant::confirm(&root).expect("write grant"),
        CleanupTarget::Quarantine(quarantine),
    )
    .expect("execution confirmation");
    fs::remove_dir(&source).expect("remove original");
    fs::create_dir(&source).expect("replace source");

    let report = CleanupExecutor::execute(
        confirmed,
        &MemoryReceiptStore::default(),
        &CancellationToken::new(),
    )
    .expect("per-entry identity failures are recorded in the receipt");
    assert_eq!(report.moved, 0);
    assert_eq!(report.failed, 1);
    assert_eq!(report.receipt().state(), OperationState::Failed);
    assert_eq!(
        report.receipt().entries().next().unwrap().error(),
        Some("cleanup source identity changed")
    );
    assert!(source.is_dir());
}

#[cfg(unix)]
#[test]
fn confirmed_directory_pin_prevents_recycled_inode_from_matching() {
    use std::os::unix::fs::MetadataExt;
    let (_directory, root, quarantine) = fixture();
    let source = root.join("target");
    fs::create_dir(&source).unwrap();
    let original = fs::metadata(&source).unwrap();
    let confirmed = CleanupExecutor::confirm(
        &plan(&root, source.clone(), 15),
        WriteGrant::confirm(&root).unwrap(),
        CleanupTarget::Quarantine(quarantine),
    )
    .unwrap();
    fs::remove_dir(&source).unwrap();
    fs::create_dir(&source).unwrap();
    let replacement = fs::metadata(&source).unwrap();
    assert_ne!(
        (original.dev(), original.ino()),
        (replacement.dev(), replacement.ino())
    );
    let report = CleanupExecutor::execute(
        confirmed,
        &MemoryReceiptStore::default(),
        &CancellationToken::new(),
    )
    .unwrap();
    assert_eq!((report.moved, report.failed), (0, 1));
    assert!(source.is_dir());
}

#[test]
fn cancellation_marks_unprocessed_entries_without_moving_them() {
    let (_directory, root, quarantine) = fixture();
    let first = root.join("target-a");
    let second = root.join("target-b");
    fs::create_dir(&first).expect("first source");
    fs::create_dir(&second).expect("second source");
    let findings = [finding(first.clone(), 1), finding(second.clone(), 1)];
    let plan = CleanupPlan::build(
        Some(&root),
        14,
        diskloom_core::cleanup::CleanupReportState::Complete,
        &findings,
        &[0, 1],
        diskloom_core::cleanup::CleanupDestination::Quarantine,
    )
    .expect("valid cleanup plan");
    let confirmed = CleanupExecutor::confirm(
        &plan,
        WriteGrant::confirm(&root).expect("write grant"),
        CleanupTarget::Quarantine(quarantine),
    )
    .expect("execution confirmation");
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let report = CleanupExecutor::execute(confirmed, &MemoryReceiptStore::default(), &cancellation)
        .expect("cancelled execution still returns receipt");

    assert_eq!(report.moved, 0);
    assert_eq!(report.failed, 0);
    assert!(report.cancelled);
    assert_eq!(report.receipt().state(), OperationState::Cancelled);
    assert!(
        report
            .receipt()
            .entries()
            .all(|entry| entry.state() == EntryState::Cancelled)
    );
    assert!(first.is_dir() && second.is_dir());
}

#[test]
fn file_receipt_store_round_trips_native_paths() {
    let (_directory, root, quarantine) = fixture();
    let source = root.join("中文目录");
    fs::create_dir(&source).expect("source");
    let plan = plan(&root, source.clone(), 15);
    let confirmed = CleanupExecutor::confirm(
        &plan,
        WriteGrant::confirm(&root).expect("write grant"),
        CleanupTarget::Quarantine(quarantine),
    )
    .expect("execution confirmation");
    let store_directory = root.parent().unwrap().join("receipts");
    let store = FileReceiptStore::new(&store_directory);
    let report =
        CleanupExecutor::execute(confirmed, &store, &CancellationToken::new()).expect("execution");
    let loaded = store
        .load(report.receipt().operation_id())
        .unwrap()
        .expect("saved receipt");

    assert_eq!(loaded.root(), root);
    assert_eq!(loaded.entries().next().unwrap().source(), source);
    assert!(
        store_directory
            .join(format!("{}.json", loaded.operation_id()))
            .is_file()
    );
}

#[test]
fn mismatched_grant_and_target_are_rejected_before_filesystem_changes() {
    let (_directory, root, quarantine) = fixture();
    let other_root = root.parent().unwrap().join("other-root");
    fs::create_dir(&other_root).expect("other root");
    let source = root.join("target");
    fs::create_dir(&source).expect("source");
    let plan = plan(&root, source, 16);

    assert_eq!(
        CleanupExecutor::confirm(
            &plan,
            WriteGrant::confirm(&other_root).expect("other grant"),
            CleanupTarget::Quarantine(quarantine.clone()),
        )
        .unwrap_err(),
        CleanupError::GrantRootMismatch
    );
    assert_eq!(
        CleanupExecutor::confirm(
            &plan,
            WriteGrant::confirm(&root).expect("write grant"),
            CleanupTarget::SystemTrash,
        )
        .unwrap_err(),
        CleanupError::TargetMismatch
    );
}
