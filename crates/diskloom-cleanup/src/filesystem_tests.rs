use super::*;
use rustix::fs::{RenameFlags, renameat_with};
use std::{fs as stdfs, os::unix::ffi::OsStringExt, os::unix::fs::symlink};

struct Fixture {
    _temp: tempfile::TempDir,
    source_root: PathBuf,
    quarantine_root: PathBuf,
    candidate: PathBuf,
    destination_parent: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        // Only canonicalize the fixture we own, to avoid /var or /tmp aliases
        // in the platform's temporary-directory spelling.
        let root = temp.path().canonicalize().unwrap();
        let source_root = root.join("source");
        let quarantine_root = root.join("quarantine");
        let candidate = source_root.join("project/target");
        let destination_parent = quarantine_root.join("operation/0");
        stdfs::create_dir_all(&candidate).unwrap();
        stdfs::create_dir_all(&destination_parent).unwrap();
        stdfs::write(candidate.join("artifact.bin"), b"synthetic").unwrap();
        stdfs::write(source_root.join("protected.txt"), b"protected").unwrap();
        Self {
            _temp: temp,
            source_root,
            quarantine_root,
            candidate,
            destination_parent,
        }
    }

    fn prepare(&self) -> Result<PreparedDirectoryMove, FilesystemError> {
        PreparedDirectoryMove::inspect(
            &self.source_root,
            &self.candidate,
            &self.quarantine_root,
            &self.destination_parent,
        )
    }

    fn destination(&self) -> PathBuf {
        self.destination_parent
            .join(self.candidate.file_name().unwrap())
    }

    fn assert_protected(&self) {
        assert_eq!(
            stdfs::read(self.source_root.join("protected.txt")).unwrap(),
            b"protected"
        );
    }
}

// This harness deliberately remains test-only. Production must not acquire
// a write capability from PreparedDirectoryMove, which is just a read-only
// preflight. B1-c must distinguish an uncertain outcome durably.
#[derive(Debug)]
enum TestMoveError {
    Before(FilesystemError),
    Syscall(Errno),
    OutcomeUncertain,
}

fn test_move(
    prepared: &PreparedDirectoryMove,
    before_syscall: impl FnOnce(),
    after_syscall: impl FnOnce(),
) -> Result<(), TestMoveError> {
    prepared.revalidate().map_err(TestMoveError::Before)?;
    let (source, destination) = prepared.parents();
    before_syscall();
    renameat_with(
        &source.file,
        &prepared.name,
        &destination.file,
        &prepared.name,
        RenameFlags::NOREPLACE,
    )
    .map_err(TestMoveError::Syscall)?;
    after_syscall();
    // Do not attempt rollback after any successful rename. The exact
    // inode moved must be inspected, and subsequent failures are uncertain.
    let matches = (|| {
        prepared.revalidate_parents()?;
        let observed = destination.open_child(&prepared.name)?;
        if observed.identity != prepared.candidate.identity {
            return Err(FilesystemError::IdentityChanged);
        }
        require_absent(source, &prepared.name)
    })();
    matches.map_err(|_| TestMoveError::OutcomeUncertain)
}

#[test]
fn preparation_is_read_only_and_real_atomic_rename_preserves_the_object() {
    let f = Fixture::new();
    let prepared = f.prepare().unwrap();
    assert!(f.candidate.is_dir());
    assert!(!f.destination().exists());
    assert_eq!(
        stdfs::read(f.candidate.join("artifact.bin")).unwrap(),
        b"synthetic"
    );
    prepared.revalidate().unwrap();
    test_move(&prepared, || {}, || {}).unwrap();
    assert!(!f.candidate.exists());
    assert_eq!(
        stdfs::read(f.destination().join("artifact.bin")).unwrap(),
        b"synthetic"
    );
    f.assert_protected();
}

#[test]
fn invalid_roots_paths_and_nonexistent_destination_parent_fail_closed() {
    let f = Fixture::new();
    assert!(matches!(
        PreparedDirectoryMove::inspect(
            &f.source_root,
            &f.source_root,
            &f.quarantine_root,
            &f.destination_parent
        ),
        Err(FilesystemError::InvalidPath)
    ));
    assert!(matches!(
        PreparedDirectoryMove::inspect(
            &f.source_root,
            &f.candidate,
            &f.source_root,
            &f.source_root
        ),
        Err(FilesystemError::OverlappingRoots)
    ));
    assert!(matches!(
        PreparedDirectoryMove::inspect(
            &f.source_root,
            &f.candidate,
            f.source_root.parent().unwrap(),
            f.source_root.parent().unwrap()
        ),
        Err(FilesystemError::OverlappingRoots)
    ));
    assert!(matches!(
        PreparedDirectoryMove::inspect(
            &f.source_root,
            &f.source_root.join("project/../project/target"),
            &f.quarantine_root,
            &f.destination_parent
        ),
        Err(FilesystemError::InvalidPath)
    ));
    assert!(matches!(
        PreparedDirectoryMove::inspect(
            &f.source_root,
            &f.candidate,
            &f.quarantine_root,
            &f.quarantine_root.join("missing")
        ),
        Err(FilesystemError::Open(_))
    ));
    assert!(matches!(
        PreparedDirectoryMove::inspect(
            &f.source_root,
            &f.candidate,
            &f.quarantine_root,
            &f.source_root
        ),
        Err(FilesystemError::InvalidPath)
    ));
    assert!(f.candidate.exists());
    assert!(!f.destination().exists());
    f.assert_protected();
}

#[test]
fn no_follow_rejects_links_at_source_leaf_intermediate_root_and_destination() {
    for case in 0..4 {
        let f = Fixture::new();
        let link = match case {
            0 => f.candidate.clone(),
            1 => f.candidate.parent().unwrap().to_path_buf(),
            2 => f.source_root.clone(),
            _ => f.destination_parent.clone(),
        };
        let moved = link.with_file_name("original");
        stdfs::rename(&link, &moved).unwrap();
        symlink(&moved, &link).unwrap();
        assert!(
            matches!(f.prepare(), Err(FilesystemError::Open(_))),
            "case {case}"
        );
        assert!(
            stdfs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(moved.is_dir());
    }
}

#[test]
fn revalidate_rejects_replaced_roots_parents_candidates_and_metadata() {
    for case in 0..6 {
        let f = Fixture::new();
        let prepared = f.prepare().unwrap();
        if case == 5 {
            // Force an observable metadata difference without assuming
            // filesystem timestamp granularity or scheduling delays.
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = stdfs::metadata(&f.candidate).unwrap().permissions();
            permissions.set_mode(permissions.mode() ^ 0o020);
            stdfs::set_permissions(&f.candidate, permissions).unwrap();
        } else {
            let path = match case {
                0 => f.source_root.clone(),
                1 => f.quarantine_root.clone(),
                2 => f.candidate.parent().unwrap().to_path_buf(),
                3 => f.destination_parent.clone(),
                _ => f.candidate.clone(),
            };
            let old = path.with_file_name("old");
            stdfs::rename(&path, &old).unwrap();
            stdfs::create_dir(&path).unwrap();
        }
        assert!(prepared.revalidate().is_err(), "case {case}");
        assert!(matches!(
            test_move(&prepared, || panic!("must not rename"), || {}),
            Err(TestMoveError::Before(_))
        ));
    }
}

#[test]
fn preexisting_destination_even_a_dangling_symlink_is_rejected() {
    for case in 0..3 {
        let f = Fixture::new();
        match case {
            0 => stdfs::create_dir(f.destination()).unwrap(),
            1 => stdfs::write(f.destination(), b"occupied").unwrap(),
            _ => symlink("missing-target", f.destination()).unwrap(),
        }
        assert!(matches!(
            f.prepare(),
            Err(FilesystemError::DestinationOccupied)
        ));
        assert!(f.candidate.exists());
        assert!(stdfs::symlink_metadata(f.destination()).is_ok());
        f.assert_protected();
    }
}

#[test]
fn race_after_final_check_cannot_overwrite_destination() {
    for case in 0..3 {
        let f = Fixture::new();
        let prepared = f.prepare().unwrap();
        let destination = f.destination();
        let result = test_move(
            &prepared,
            || match case {
                0 => stdfs::create_dir(&destination).unwrap(),
                1 => stdfs::write(&destination, b"protected destination").unwrap(),
                _ => symlink("missing-target", &destination).unwrap(),
            },
            || panic!("a conflicting rename must not succeed"),
        );
        assert!(
            matches!(result, Err(TestMoveError::Syscall(_))),
            "{result:?}"
        );
        match case {
            0 => assert!(destination.is_dir()),
            1 => assert_eq!(stdfs::read(&destination).unwrap(), b"protected destination"),
            _ => assert_eq!(
                stdfs::read_link(&destination).unwrap(),
                PathBuf::from("missing-target")
            ),
        }
        assert_eq!(
            stdfs::read(f.candidate.join("artifact.bin")).unwrap(),
            b"synthetic"
        );
        f.assert_protected();
    }
}

#[test]
fn failed_post_rename_observation_is_uncertain_and_never_rolls_back() {
    let f = Fixture::new();
    let prepared = f.prepare().unwrap();
    let moved = f.destination().with_file_name("externally-renamed");
    let result = test_move(
        &prepared,
        || {},
        || stdfs::rename(f.destination(), &moved).unwrap(),
    );
    assert!(matches!(result, Err(TestMoveError::OutcomeUncertain)));
    assert!(!f.candidate.exists());
    assert_eq!(
        stdfs::read(moved.join("artifact.bin")).unwrap(),
        b"synthetic"
    );
    f.assert_protected();
}

#[test]
fn source_replacement_after_last_check_is_uncertain_not_a_safe_move() {
    // Only synthetic directories under our own TempDir are used. This is
    // negative evidence: POSIX no-replace protects the destination but
    // cannot atomically bind the source basename to an expected inode.
    let f = Fixture::new();
    let prepared = f.prepare().unwrap();
    let original = f.candidate.with_file_name("original-target");
    let result = test_move(
        &prepared,
        || {
            stdfs::rename(&f.candidate, &original).unwrap();
            stdfs::create_dir(&f.candidate).unwrap();
            stdfs::write(f.candidate.join("replacement.bin"), b"replacement").unwrap();
        },
        || {},
    );
    assert!(matches!(result, Err(TestMoveError::OutcomeUncertain)));
    assert_eq!(
        stdfs::read(original.join("artifact.bin")).unwrap(),
        b"synthetic"
    );
    assert_eq!(
        stdfs::read(f.destination().join("replacement.bin")).unwrap(),
        b"replacement"
    );
    assert!(!f.candidate.exists());
    f.assert_protected();
}

#[test]
fn native_non_unicode_names_are_not_lossily_converted() {
    let mut f = Fixture::new();
    let name = OsString::from_vec(vec![b't', b'a', 0xff, b'r']);
    let path = f.candidate.with_file_name(&name);
    match stdfs::rename(&f.candidate, &path) {
        Ok(()) => {}
        Err(error)
            if cfg!(target_os = "macos")
                && matches!(
                    error.raw_os_error(),
                    Some(libc::EILSEQ) | Some(libc::EINVAL)
                ) =>
        {
            // Some macOS filesystems reject this native name. No lossy
            // conversion or mutation is attempted to work around that.
            assert_eq!(
                stdfs::read(f.candidate.join("artifact.bin")).unwrap(),
                b"synthetic"
            );
            eprintln!(
                "Native non-Unicode fixture name refused by filesystem: {error}; no lossy fallback"
            );
            return;
        }
        Err(error) => panic!("{error}"),
    }
    f.candidate = path;
    let prepared = f.prepare().unwrap();
    assert_eq!(prepared.name, name);
    test_move(&prepared, || {}, || {}).unwrap();
    assert!(f.destination().join("artifact.bin").is_file());
}

#[test]
fn depth_budget_rejects_without_opening_any_component() {
    let path = PathBuf::from("/").join(vec!["a"; MAX_COMPONENTS + 1].join("/"));
    assert!(matches!(
        AbsoluteChain::open(&path),
        Err(FilesystemError::DepthLimit)
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn actual_mount_boundary_is_detected_without_writing_to_mount() {
    let root = AbsoluteChain::open(Path::new("/")).unwrap();
    let procfs = root.root().open_child(OsStr::new("proc")).unwrap();
    assert_ne!(procfs.identity.mount, root.root().identity.mount);
    assert!(matches!(
        RelativeChain::open(root.root(), vec![OsString::from("proc")]),
        Err(FilesystemError::MountBoundary)
    ));
}

#[test]
fn test_failure_preserves_error_classification() {
    let f = Fixture::new();
    let prepared = f.prepare().unwrap();
    stdfs::create_dir(f.destination()).unwrap();
    let err = test_move(&prepared, || {}, || {}).unwrap_err();
    match err {
        TestMoveError::Before(error) => {
            assert!(matches!(error, FilesystemError::DestinationOccupied))
        }
        other => panic!("unexpected {other:?}"),
    }
    stdfs::remove_dir(f.destination()).unwrap();
    let err = test_move(
        &prepared,
        || stdfs::create_dir(f.destination()).unwrap(),
        || {},
    )
    .unwrap_err();
    match err {
        TestMoveError::Syscall(error) => assert!(matches!(error, Errno::EXIST | Errno::NOTEMPTY)),
        other => panic!("unexpected {other:?}"),
    }
}
