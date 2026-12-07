//! Native, signed P1-S4 sandbox fixture probe. Never part of the desktop binary.
//!
//! Only the dedicated generated marker files and create-new write probes are
//! touched. Interactive modes use the actual native picker, broker and worker.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("requires native macOS");
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
mod macos {
    use diskloom_access::{Broker, FileStore, GrantRef, Revocation, ScanLimits, ScanTermination};
    use diskloom_access_macos::{begin_pick_directory, open_bookmark_broker, run_job_with_tree};
    use objc2::{MainThreadMarker, rc::autoreleasepool};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{
        NSFileManager, NSHomeDirectory, NSSearchPathDirectory, NSSearchPathDomainMask,
    };
    use std::{
        fs::{self, OpenOptions},
        io::{self, Write},
        path::{Component, Path, PathBuf},
        process,
    };

    const MARKER: &[u8] = b"1234567";
    const OUTSIDE: &[u8] = b"outside-marker";

    fn denied<T>(result: io::Result<T>, label: &str) {
        match result {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                println!("denied {label}: errno={:?}", error.raw_os_error());
            }
            Err(error) => panic!("{label}: expected OS permission denial, got {error}"),
            Ok(_) => panic!("{label}: unexpectedly allowed"),
        }
    }

    fn read_marker(dir: &Path, expected: &[u8]) {
        assert_eq!(
            fs::read(dir.join("marker.bin")).expect("fixture read"),
            expected
        );
    }

    fn deny_read(dir: &Path, label: &str) {
        denied(fs::read(dir.join("marker.bin")), label);
    }

    fn write_probe(dir: &Path) -> io::Result<fs::File> {
        // Never overwrite an existing file. No content is written.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join("write-probe"))
    }

    fn deny_write(dir: &Path, label: &str) {
        denied(write_probe(dir), label);
    }

    fn control(root: &Path) {
        for (name, marker) in [("selected", MARKER), ("outside", OUTSIDE)] {
            let dir = root.join(name);
            read_marker(&dir, marker);
            drop(write_probe(&dir).expect("unsandboxed create-new control"));
            fs::remove_file(dir.join("write-probe")).expect("remove own empty probe");
        }
    }

    fn deny_all(root: &Path) {
        deny_read(
            &root.join("selected"),
            "selected without active scope: read",
        );
        deny_write(
            &root.join("selected"),
            "selected without active scope: create-new",
        );
        deny_read(&root.join("outside"), "unselected sibling: read");
        deny_write(&root.join("outside"), "unselected sibling: create-new");
    }

    fn verify_qa_container(bundle: &str) {
        assert!(
            bundle.starts_with("com.diskloom.qa.sandbox.")
                && bundle
                    .strip_prefix("com.diskloom.qa.sandbox.")
                    .is_some_and(|s| { s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) }),
            "refuse non-QA container identity"
        );
        // Check the actual Foundation-resolved home and Application Support,
        // not HOME supplied by the caller. Never open the production catalog.
        autoreleasepool(|_| {
            let suffix = PathBuf::from("Library/Containers")
                .join(bundle)
                .join("Data");
            let home = PathBuf::from(NSHomeDirectory().to_string());
            assert!(home.ends_with(&suffix), "not an isolated QA app container");
            let support = NSFileManager::defaultManager()
                .URLForDirectory_inDomain_appropriateForURL_create_error(
                    NSSearchPathDirectory::ApplicationSupportDirectory,
                    NSSearchPathDomainMask::UserDomainMask,
                    None,
                    false,
                )
                .expect("QA Application Support URL");
            let path = PathBuf::from(support.path().expect("local support path").to_string());
            assert_eq!(path, home.join("Library/Application Support"));
        });
    }

    fn current_grant(broker: &Broker<FileStore>, root: &Path) -> GrantRef {
        let list = broker.list().expect("catalog list");
        assert_eq!(list.len(), 1, "expected exactly one explicit QA grant");
        assert_eq!(list[0].display_path, root.join("selected"));
        list[0].grant
    }

    fn cycles(broker: &Broker<FileStore>, root: &Path, count: usize) {
        for _ in 0..count {
            let grant = current_grant(broker, root);
            let job = broker
                .admit(grant)
                .expect("admit explicitly selected grant");
            let mut observed = false;
            let result = run_job_with_tree(job, ScanLimits::default(), |_| {
                if !observed {
                    observed = true;
                    read_marker(&root.join("selected"), MARKER);
                    deny_write(&root.join("selected"), "read-only scope: create-new");
                    deny_read(
                        &root.join("outside"),
                        "unselected sibling during scan: read",
                    );
                    deny_write(
                        &root.join("outside"),
                        "unselected sibling during scan: create-new",
                    );
                }
            });
            assert!(observed, "no real scanner event");
            assert_eq!(result.finished.result, Ok(ScanTermination::Completed));
            let snapshot = result.snapshot.expect("authorized tree");
            assert_eq!(snapshot.grant, current_grant(broker, root));
            assert_eq!(snapshot.tree.root(), root.join("selected"));
            assert_eq!(snapshot.tree.node_count(), 2);
            let node = snapshot.tree.node(snapshot.tree.root_id()).expect("root");
            assert_eq!(node.measured_bytes(), MARKER.len() as u128);
            assert!(node.completeness().is_complete());
            assert!(broker.active_job().expect("active job").is_none());
            // This is after the actual worker returns and releases its scope.
            deny_all(root);
        }
        println!("cycles={count}");
    }

    fn revoke_during_scan(broker: &Broker<FileStore>, root: &Path) {
        let grant = current_grant(broker, root);
        let job = broker.admit(grant).expect("admit grant for revocation");
        let mut observed = false;
        let result = run_job_with_tree(job, ScanLimits::default(), |_| {
            if !observed {
                observed = true;
                read_marker(&root.join("selected"), MARKER);
                assert!(matches!(
                    broker.revoke(grant.id).expect("durable revoke"),
                    Revocation::Draining(_)
                ));
                assert!(broker.admit(grant).is_err(), "revoked grant readmitted");
            }
        });
        assert!(observed);
        assert_eq!(result.finished.result, Ok(ScanTermination::Cancelled));
        assert!(result.snapshot.is_none(), "revoked snapshot escaped");
        assert!(broker.active_job().expect("active job").is_none());
        assert!(broker.list().expect("catalog").is_empty());
        assert!(broker.admit(grant).is_err());
        deny_all(root);
    }

    fn finish(mode: &str) {
        println!("P1_S4_SANDBOX_OK {mode}");
        io::stdout().flush().expect("flush evidence");
    }

    fn interactive(mode: String, root: PathBuf, bundle: String) {
        // No grant is minted from the path argument. It is only an expected
        // fixture identity. The user must select it in the native panel.
        verify_qa_container(&bundle);
        deny_all(&root);
        let mtm = MainThreadMarker::new().expect("main thread");
        let app = NSApplication::sharedApplication(mtm);
        app.finishLaunching();
        app.activate();
        begin_pick_directory(move |selected| {
            std::thread::spawn(move || {
                let completed = std::panic::catch_unwind(|| {
                    let broker = open_bookmark_broker().expect("isolated native catalog");
                    assert!(broker.list().expect("catalog").is_empty());
                    let selection = selected.expect("native directory picker");
                    if mode == "cancel" {
                        assert!(selection.is_none(), "expected actual user cancellation");
                        assert!(broker.list().expect("catalog").is_empty());
                        deny_all(&root);
                    } else {
                        let selection = selection.expect("explicit user directory selection");
                        assert_eq!(selection.display_path(), root.join("selected"));
                        selection
                            .persist(&broker, None)
                            .expect("persist native read-only bookmark");
                        deny_all(&root);
                        cycles(&broker, &root, 100);
                    }
                    drop(broker);
                    finish(&mode);
                });
                // All worker scopes and store handles have been dropped before
                // a successful exit; the parent imposes a bounded timeout.
                process::exit(if completed.is_ok() { 0 } else { 1 });
            });
        })
        .expect("begin native picker");
        app.run();
        panic!("native event loop exited without a completed picker");
    }

    pub(super) fn run() {
        let args: Vec<_> = std::env::args_os().collect();
        assert_eq!(args.len(), 4, "usage: probe MODE FIXTURE_ROOT QA_BUNDLE_ID");
        let mode = args[1].to_str().expect("mode").to_owned();
        let root = PathBuf::from(&args[2]);
        let bundle = args[3].to_str().expect("QA bundle ID").to_owned();
        assert!(
            root.is_absolute()
                && !root.components().any(|c| c == Component::ParentDir)
                && root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| { s.starts_with("diskloom-sandbox-qa-") }),
            "refuse non-fixture path"
        );
        match mode.as_str() {
            "control" => control(&root),
            "deny" => deny_all(&root),
            "cancel" | "select" => interactive(mode.clone(), root, bundle),
            "restore" | "revoke" | "empty" => {
                verify_qa_container(&bundle);
                deny_all(&root);
                let broker = open_bookmark_broker().expect("isolated native catalog");
                match mode.as_str() {
                    "restore" => cycles(&broker, &root, 1),
                    "revoke" => revoke_during_scan(&broker, &root),
                    "empty" => assert!(broker.list().expect("catalog").is_empty()),
                    _ => unreachable!(),
                }
            }
            _ => panic!("unknown probe mode"),
        }
        finish(&mode);
    }
}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}
