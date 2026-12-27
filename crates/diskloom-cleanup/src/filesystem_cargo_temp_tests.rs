use super::*;
use diskloom_core::{ScanEvent, ScanRequest, cleanup::CleanupReportState};
use diskloom_scanner::{ScanControl, cargo_temp::scan};
use std::{
    fs::{self, File, FileTimes},
    os::unix::fs::symlink,
    path::PathBuf,
    time::{Duration, SystemTime},
};

pub(super) struct Fixture {
    pub(super) _temp: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) quarantine: PathBuf,
}

pub(super) fn age_tree(path: &Path, time: SystemTime) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            age_tree(&entry.unwrap().path(), time);
        }
    }
    File::open(path)
        .unwrap()
        .set_times(FileTimes::new().set_modified(time))
        .unwrap();
}

impl Fixture {
    pub(super) fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("custom-cargo-root");
        let quarantine = base.join("quarantine");
        fs::create_dir_all(root.join("debug/build/crate")).unwrap();
        fs::create_dir_all(root.join("debug/incremental")).unwrap();
        fs::create_dir(&quarantine).unwrap();
        fs::write(root.join("CACHEDIR.TAG"), b"Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n").unwrap();
        fs::write(root.join(".rustc_info.json"), b"{}").unwrap();
        fs::write(root.join("debug/.cargo-lock"), b"").unwrap();
        fs::write(root.join("debug/build/crate/output"), b"abc").unwrap();
        fs::write(root.join("debug/incremental/output"), b"defg").unwrap();
        age_tree(&root, SystemTime::now() - Duration::from_secs(48 * 3600));
        Self {
            _temp: temp,
            root,
            quarantine,
        }
    }

    pub(super) fn findings(&self) -> Vec<Finding> {
        let mut findings = Vec::new();
        scan(
            &ScanRequest::new(vec![self.root.clone()]),
            &ScanControl::new(),
            |event| match event {
                ScanEvent::Finding(finding) => findings.push(finding),
                ScanEvent::Warning { path, message } => eprintln!("{}: {message}", path.display()),
                _ => {}
            },
        )
        .unwrap();
        findings
    }

    pub(super) fn plan(&self, findings: &[Finding]) -> CleanupPlan {
        CleanupPlan::build(
            Some(&self.root),
            1,
            CleanupReportState::Complete,
            findings,
            &(0..findings.len()).collect::<Vec<_>>(),
            CleanupDestination::Quarantine,
        )
        .unwrap()
    }

    pub(super) fn inspect(
        &self,
        plan: CleanupPlan,
    ) -> Result<PreparedCleanupPlan, PlanPreflightError> {
        PreparedCleanupPlan::inspect(
            plan,
            &self.quarantine,
            PlanLimits::default(),
            &CancellationToken::new(),
        )
    }
}

#[test]
fn cargo_cache_preflight_accepts_only_the_selected_sibling_directories() {
    let f = Fixture::new();
    let findings = f.findings();
    assert_eq!(findings.len(), 2);
    assert!(
        findings
            .iter()
            .all(|finding| finding.rule_id == "rust.temp_cache")
    );
    let prepared = f.inspect(f.plan(&findings)).unwrap();
    assert_eq!(prepared.observation().logical_bytes, 7);
    prepared.revalidate(&CancellationToken::new()).unwrap();
    assert!(f.root.join("debug/build").is_dir());
    assert_eq!(fs::read_dir(&f.quarantine).unwrap().count(), 0);
}

#[test]
fn changed_cache_or_marker_cannot_be_confirmed() {
    let f = Fixture::new();
    let plan = f.plan(&f.findings());
    let prepared = f.inspect(plan).unwrap();
    fs::write(f.root.join("debug/build/crate/output"), b"new").unwrap();
    assert!(prepared.revalidate(&CancellationToken::new()).is_err());

    let f = Fixture::new();
    let plan = f.plan(&f.findings());
    fs::write(f.root.join("CACHEDIR.TAG"), b"not a Cargo cache").unwrap();
    assert!(f.inspect(plan).is_err());
}

#[test]
fn forged_finding_cannot_expand_to_the_entire_target_or_linked_content() {
    let f = Fixture::new();
    let mut findings = f.findings();
    findings[0].path = f.root.join("debug");
    let forged = CleanupPlan::build(
        Some(&f.root),
        1,
        CleanupReportState::Complete,
        &findings,
        &[0],
        CleanupDestination::Quarantine,
    )
    .unwrap();
    assert!(f.inspect(forged).is_err());

    let f = Fixture::new();
    let plan = f.plan(&f.findings());
    symlink(f.root.join("CACHEDIR.TAG"), f.root.join("debug/build/link")).unwrap();
    assert!(f.inspect(plan).is_err());
}

#[test]
fn fresh_descendants_and_git_metadata_are_rejected_after_scan() {
    for name in ["recent", ".git"] {
        let f = Fixture::new();
        let plan = f.plan(&f.findings());
        fs::write(f.root.join("debug/build").join(name), b"protected").unwrap();
        if name == ".git" {
            age_tree(&f.root, SystemTime::now() - Duration::from_secs(48 * 3600));
        }
        assert!(f.inspect(plan).is_err(), "{name}");
    }
}

#[test]
fn hard_links_require_single_system_trash_instead_of_quarantine() {
    let f = Fixture::new();
    let outside = f.root.parent().unwrap().join("other-name");
    fs::hard_link(f.root.join("debug/build/crate/output"), &outside).unwrap();
    let findings = f.findings();
    let index = findings
        .iter()
        .position(|f| f.path.ends_with("build"))
        .unwrap();
    let quarantine = CleanupPlan::build(
        Some(&f.root),
        1,
        CleanupReportState::Complete,
        &findings,
        &[index],
        CleanupDestination::Quarantine,
    )
    .unwrap();
    assert!(matches!(
        f.inspect(quarantine),
        Err(PlanPreflightError::LinkedCargoCache)
    ));
    let trash = CleanupPlan::build(
        Some(&f.root),
        1,
        CleanupReportState::Complete,
        &findings,
        &[index],
        CleanupDestination::SystemTrash,
    )
    .unwrap();
    let prepared = PreparedCleanupPlan::inspect_with_protected_root(
        trash,
        &f.quarantine,
        CleanupDestination::SystemTrash,
        PlanLimits::default(),
        &CancellationToken::new(),
    )
    .unwrap();
    prepared.revalidate(&CancellationToken::new()).unwrap();
    assert_eq!(fs::read(outside).unwrap(), b"abc");
}
