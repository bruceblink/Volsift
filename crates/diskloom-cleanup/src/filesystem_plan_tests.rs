use super::*;
use diskloom_core::{ScanEvent, ScanRequest, cleanup::CleanupReportState};
use diskloom_scanner::{ScanControl, scan};
use std::{
    fs as stdfs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
};

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    quarantine: PathBuf,
    first: PathBuf,
    second: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let root = base.join("source");
        let quarantine = base.join("quarantine");
        let first = root.join("first/target");
        let second = root.join("second/target");
        stdfs::create_dir_all(first.join("nested")).unwrap();
        stdfs::create_dir_all(&second).unwrap();
        stdfs::create_dir(&quarantine).unwrap();
        for candidate in [&first, &second] {
            stdfs::write(
                candidate.parent().unwrap().join("Cargo.toml"),
                b"[package]\nname='fixture'\n",
            )
            .unwrap();
        }
        stdfs::write(first.join("nested/artifact"), b"alpha").unwrap();
        stdfs::write(second.join("artifact"), b"beta").unwrap();
        stdfs::write(root.join("sentinel"), b"protected").unwrap();
        Self {
            _temp: temp,
            root,
            quarantine,
            first,
            second,
        }
    }

    fn findings(&self) -> Vec<Finding> {
        let mut findings = Vec::new();
        let mut complete = false;
        scan(
            &ScanRequest::new(vec![self.root.clone()]),
            &ScanControl::new(),
            |event| match event {
                ScanEvent::Finding(finding) => findings.push(finding),
                ScanEvent::Completed { completeness, .. } => complete = completeness.is_complete(),
                _ => {}
            },
        )
        .unwrap();
        assert!(complete);
        assert_eq!(findings.len(), 2);
        findings
    }

    fn plan_from(&self, findings: &[Finding]) -> CleanupPlan {
        CleanupPlan::build(
            Some(&self.root),
            71,
            CleanupReportState::Complete,
            findings,
            &(0..findings.len()).collect::<Vec<_>>(),
            CleanupDestination::Quarantine,
        )
        .unwrap()
    }

    fn plan(&self) -> CleanupPlan {
        self.plan_from(&self.findings())
    }

    fn inspect(&self, plan: CleanupPlan) -> Result<PreparedCleanupPlan, PlanPreflightError> {
        PreparedCleanupPlan::inspect(
            plan,
            &self.quarantine,
            PlanLimits::default(),
            &CancellationToken::new(),
        )
    }

    fn unchanged(&self) {
        assert!(self.first.is_dir());
        assert!(self.second.is_dir());
        assert_eq!(
            stdfs::read(self.root.join("sentinel")).unwrap(),
            b"protected"
        );
        assert_eq!(stdfs::read_dir(&self.quarantine).unwrap().count(), 0);
    }
}

#[test]
fn actual_scanner_plan_has_exact_statistics_and_no_mutation() {
    let f = Fixture::new();
    let plan = f.plan();
    let prepared = f.inspect(plan).unwrap();
    let observed = prepared.observation();
    assert_eq!(observed.report_revision, 71);
    assert_eq!(observed.selected_count, 2);
    assert_eq!(observed.observed_entries, 3);
    assert_eq!(observed.logical_bytes, 9);
    assert!(observed.pinned_dirs <= PlanLimits::default().pinned_dirs);
    prepared.revalidate(&CancellationToken::new()).unwrap();
    f.unchanged();
    assert_eq!(
        stdfs::read(f.first.join("nested/artifact")).unwrap(),
        b"alpha"
    );
}

#[test]
fn project_markers_must_still_be_regular_files() {
    for case in 0..3 {
        let f = Fixture::new();
        let plan = f.plan();
        let marker = f.first.parent().unwrap().join("Cargo.toml");
        stdfs::remove_file(&marker).unwrap();
        match case {
            0 => {}
            1 => stdfs::create_dir(&marker).unwrap(),
            _ => symlink(f.second.parent().unwrap().join("Cargo.toml"), &marker).unwrap(),
        }
        assert!(matches!(
            f.inspect(plan),
            Err(PlanPreflightError::RuleChanged)
        ));
        f.unchanged();
    }
}

#[test]
fn forged_rule_metadata_and_changed_report_statistics_are_rejected() {
    let f = Fixture::new();
    let mut findings = f.findings();
    findings[0].rule_id = "wrong.rule".to_owned();
    assert!(matches!(
        f.inspect(f.plan_from(&findings)),
        Err(PlanPreflightError::RuleChanged)
    ));
    let mut findings = f.findings();
    findings[0].bytes += 1;
    assert!(matches!(
        f.inspect(f.plan_from(&findings)),
        Err(PlanPreflightError::StatisticsChanged)
    ));
    let plan = f.plan();
    stdfs::write(f.first.join("nested/artifact"), b"changed bytes").unwrap();
    assert!(matches!(
        f.inspect(plan),
        Err(PlanPreflightError::StatisticsChanged)
    ));
    f.unchanged();
}

#[test]
fn within_candidate_hard_links_keep_scanner_counting_semantics() {
    let f = Fixture::new();
    stdfs::hard_link(f.first.join("nested/artifact"), f.first.join("duplicate")).unwrap();
    let observed = f.inspect(f.plan()).unwrap().observation();
    assert_eq!(observed.observed_entries, 4);
    assert_eq!(observed.logical_bytes, 9);
    f.unchanged();
}

#[test]
fn hard_links_between_candidates_fail_closed() {
    let f = Fixture::new();
    stdfs::hard_link(f.first.join("nested/artifact"), f.second.join("shared")).unwrap();
    assert!(matches!(
        f.inspect(f.plan()),
        Err(PlanPreflightError::OverlappingIdentity)
    ));
    f.unchanged();
}

#[test]
fn duplicate_directory_objects_are_rejected_independent_of_path_spelling() {
    let mut identities = Identities::default();
    identities.directory((1, 20)).unwrap();
    identities.directory((1, 21)).unwrap();
    assert!(matches!(
        identities.directory((1, 20)),
        Err(PlanPreflightError::OverlappingIdentity)
    ));
    // The same inode number on another device is not the same object.
    identities.directory((2, 20)).unwrap();
}

#[test]
fn nested_links_and_special_entries_do_not_pass_preflight() {
    let f = Fixture::new();
    let plan = f.plan();
    let link = f.first.join("nested/link");
    symlink(&f.second, &link).unwrap();
    assert!(matches!(
        f.inspect(plan),
        Err(PlanPreflightError::UnsupportedObject)
    ));
    stdfs::remove_file(&link).unwrap();
    let plan = f.plan();
    // A FIFO in a disposable directory is a special entry. Never open
    // it for I/O (which could block), or infer regular-file semantics.
    #[cfg(target_os = "linux")]
    {
        let dir = AbsoluteChain::open(&f.first).unwrap();
        rustix::fs::mkfifoat(&dir.root().file, "pipe", rustix::fs::Mode::RUSR).unwrap();
    }
    #[cfg(target_os = "macos")]
    {
        // Darwin has no mkfifoat. Invoke its fixed test-only utility,
        // with the exact fixture path as an argument, not a shell command.
        assert!(
            std::process::Command::new("/usr/bin/mkfifo")
                .arg(f.first.join("pipe"))
                .status()
                .unwrap()
                .success()
        );
    }
    assert!(matches!(
        f.inspect(plan),
        Err(PlanPreflightError::UnsupportedObject)
    ));
    f.unchanged();
}

#[test]
fn revalidation_detects_equal_count_and_size_renames_and_metadata_changes() {
    for case in 0..3 {
        let f = Fixture::new();
        let prepared = f.inspect(f.plan()).unwrap();
        let artifact = f.first.join("nested/artifact");
        match case {
            0 => stdfs::rename(&artifact, artifact.with_file_name("renamed")).unwrap(),
            1 => {
                let mut permissions = stdfs::metadata(&artifact).unwrap().permissions();
                permissions.set_mode(permissions.mode() ^ 0o020);
                stdfs::set_permissions(&artifact, permissions).unwrap();
            }
            _ => {
                let marker = f.first.parent().unwrap().join("Cargo.toml");
                stdfs::rename(&marker, marker.with_file_name("old-marker")).unwrap();
                stdfs::write(marker, b"[package]\nname='fixture'\n").unwrap();
            }
        }
        assert!(matches!(
            prepared.revalidate(&CancellationToken::new()),
            Err(PlanPreflightError::ObservationChanged)
        ));
        f.unchanged();
    }
}

#[test]
fn revalidation_rejects_parent_replacement_and_quarantine_replacement() {
    for case in 0..2 {
        let f = Fixture::new();
        let prepared = f.inspect(f.plan()).unwrap();
        let path = if case == 0 {
            f.first.parent().unwrap()
        } else {
            f.quarantine.as_path()
        };
        let old = path.with_file_name("replaced");
        stdfs::rename(path, &old).unwrap();
        stdfs::create_dir(path).unwrap();
        assert!(prepared.revalidate(&CancellationToken::new()).is_err());
        assert!(old.is_dir());
    }
}

#[test]
fn root_overlap_and_non_quarantine_plan_fail_closed() {
    let f = Fixture::new();
    assert!(matches!(
        PreparedCleanupPlan::inspect(
            f.plan(),
            &f.root,
            PlanLimits::default(),
            &CancellationToken::new()
        ),
        Err(PlanPreflightError::Filesystem(
            FilesystemError::OverlappingRoots
        ))
    ));
    let findings = f.findings();
    let plan = CleanupPlan::build(
        Some(&f.root),
        71,
        CleanupReportState::Complete,
        &findings,
        &[0, 1],
        CleanupDestination::SystemTrash,
    )
    .unwrap();
    assert!(matches!(
        f.inspect(plan),
        Err(PlanPreflightError::InvalidPlan)
    ));
    f.unchanged();
}

#[test]
fn resource_limits_fail_closed_without_partial_success() {
    let f = Fixture::new();
    for limits in [
        PlanLimits {
            pinned_dirs: 1,
            ..PlanLimits::default()
        },
        PlanLimits {
            entries: 2,
            ..PlanLimits::default()
        },
        PlanLimits {
            path_bytes: 1,
            ..PlanLimits::default()
        },
        PlanLimits {
            depth: 1,
            ..PlanLimits::default()
        },
    ] {
        assert!(matches!(
            PreparedCleanupPlan::inspect(
                f.plan(),
                &f.quarantine,
                limits,
                &CancellationToken::new()
            ),
            Err(PlanPreflightError::Budget)
        ));
    }
    for limits in [
        PlanLimits {
            pinned_dirs: MAX_PINNED_DIRS + 1,
            ..PlanLimits::default()
        },
        PlanLimits {
            entries: 0,
            ..PlanLimits::default()
        },
        PlanLimits {
            path_bytes: MAX_PATH_BYTES + 1,
            ..PlanLimits::default()
        },
        PlanLimits {
            depth: MAX_DEPTH + 1,
            ..PlanLimits::default()
        },
    ] {
        assert!(matches!(
            PreparedCleanupPlan::inspect(
                f.plan(),
                &f.quarantine,
                limits,
                &CancellationToken::new()
            ),
            Err(PlanPreflightError::InvalidLimits)
        ));
    }
    f.unchanged();
}

#[test]
fn exact_observation_budget_and_cancellation() {
    let f = Fixture::new();
    let token = CancellationToken::new();
    let prepared = PreparedCleanupPlan::inspect(
        f.plan(),
        &f.quarantine,
        PlanLimits {
            entries: 3,
            depth: 2,
            ..PlanLimits::default()
        },
        &token,
    )
    .unwrap();
    token.cancel();
    assert!(matches!(
        prepared.revalidate(&token),
        Err(PlanPreflightError::Cancelled)
    ));
    assert!(matches!(
        PreparedCleanupPlan::inspect(f.plan(), &f.quarantine, PlanLimits::default(), &token),
        Err(PlanPreflightError::Cancelled)
    ));
    f.unchanged();
}

#[cfg(target_os = "linux")]
#[test]
fn actual_nested_mount_entry_is_not_accepted_as_same_scope() {
    // This only reads actual metadata; it creates no mount and writes
    // nothing outside the test-owned fixtures.
    let root = AbsoluteChain::open(Path::new("/")).unwrap();
    assert!(matches!(
        observe_entry(root.root(), OsStr::new("proc"), &root.root().identity),
        Err(PlanPreflightError::Filesystem(
            FilesystemError::MountBoundary
        ))
    ));
    let f = Fixture::new();
    let root = AbsoluteChain::open(&f.first).unwrap();
    let mut incorrect = root.root().identity.clone();
    incorrect.mount = incorrect.mount.wrapping_add(1);
    assert!(matches!(
        observe_entry(root.root(), OsStr::new("nested"), &incorrect),
        Err(PlanPreflightError::Filesystem(
            FilesystemError::MountBoundary
        ))
    ));
}

#[test]
fn protected_root_ancestry_cannot_be_reused_as_a_candidate_object() {
    let f = Fixture::new();
    let source = AbsoluteChain::open(&f.root).unwrap();
    let quarantine = AbsoluteChain::open(&f.quarantine).unwrap();
    let mut identities = Identities::protect_roots(&source, &quarantine);
    for dir in source.dirs.iter().chain(&quarantine.dirs) {
        assert!(matches!(
            identities.directory(object_key(&dir.identity)),
            Err(PlanPreflightError::OverlappingIdentity)
        ));
    }
    f.unchanged();
}

#[cfg(target_os = "macos")]
#[test]
fn actual_case_alias_of_a_candidate_is_rejected_when_supported() {
    use std::os::unix::fs::MetadataExt;
    let f = Fixture::new();
    let alias = f.root.join("FIRST").join("target");
    let alias_meta = match stdfs::metadata(&alias) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("P4_B1_CASE_ALIAS status=not_applicable case_sensitive_fixture");
            f.unchanged();
            return;
        }
        Err(error) => panic!("case alias observation failed: {error}"),
    };
    let original_meta = stdfs::metadata(&f.first).unwrap();
    assert_eq!(
        (alias_meta.dev(), alias_meta.ino()),
        (original_meta.dev(), original_meta.ino())
    );
    // The scanner produces only the original finding. Deliberately construct
    // a lexically different but physically identical selected path to test
    // a malformed/replayed plan, not a second real scan finding.
    let mut findings = f.findings();
    let mut duplicate = findings
        .iter()
        .find(|item| item.path == f.first)
        .unwrap()
        .clone();
    duplicate.path = alias;
    findings.push(duplicate);
    assert!(matches!(
        f.inspect(f.plan_from(&findings)),
        Err(PlanPreflightError::OverlappingIdentity)
    ));
    eprintln!("P4_B1_CASE_ALIAS status=rejected same_device_and_inode");
    f.unchanged();
}
