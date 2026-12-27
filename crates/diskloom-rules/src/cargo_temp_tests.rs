use std::{fs, path::Path};

use super::*;

fn fixture(root: &Path) {
    fs::create_dir_all(root.join("debug/incremental")).unwrap();
    fs::write(root.join("CACHEDIR.TAG"), TAG).unwrap();
    fs::write(root.join(".rustc_info.json"), b"{}").unwrap();
    fs::write(root.join("debug/.cargo-lock"), b"").unwrap();
}

#[test]
fn only_recognizes_cargo_structure_inside_system_temp() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("custom-name");
    fixture(&root);
    assert!(check_root(&root).is_ok());
    assert_eq!(
        classify(&root.join("debug/incremental")).unwrap().rule_id,
        "rust.temp_cache"
    );
    assert!(classify(&root.join("debug")).is_none());
    assert!(classify(&root.join("debug/other")).is_none());
    fs::write(root.join("CACHEDIR.TAG"), b"not a Cargo tag").unwrap();
    assert!(check_root(&root).is_err());
    assert!(classify(&root.join("debug/incremental")).is_none());
}

#[test]
fn rejects_symlink_markers_and_noncanonical_paths() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("target");
    fixture(&root);
    let tag = root.join("CACHEDIR.TAG");
    fs::rename(&tag, root.join("other")).unwrap();
    std::os::unix::fs::symlink(root.join("other"), &tag).unwrap();
    assert!(check_root(&root).is_err());
    fs::remove_file(tag).unwrap();
    fs::rename(root.join("other"), root.join("CACHEDIR.TAG")).unwrap();
    assert!(check_root(&root.join("../target")).is_err());
    std::os::unix::fs::symlink(&root, temp.path().join("link")).unwrap();
    assert!(check_root(&temp.path().join("link")).is_err());
}

#[test]
fn checks_other_processes_but_ignores_own_open_handles() {
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::SystemTime,
    };

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("缓存 space");
    fixture(&root);
    let old = SystemTime::now() - Duration::from_secs(48 * 3600);
    for path in [
        &root,
        &root.join("CACHEDIR.TAG"),
        &root.join(".rustc_info.json"),
        &root.join("debug/.cargo-lock"),
    ] {
        File::open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(old))
            .unwrap();
    }
    let _own_handle = File::open(root.join("debug/incremental")).unwrap();
    assert!(check_idle(&root).is_ok());
    let file = root.join("debug/incremental/文件 name");
    fs::write(&file, b"data").unwrap();
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            "exec 3< \"$1\"; printf ready; exec /bin/sleep 60",
            "_",
        ])
        .arg(&file)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = [0; 5];
    let read = child.stdout.take().unwrap().read_exact(&mut ready);
    let result = check_idle(&root);
    let _ = child.kill();
    let _ = child.wait();
    assert!(read.is_ok());
    assert_eq!(&ready, b"ready");
    assert!(result.is_err());
}

#[test]
fn holds_cargo_lock_in_child_process() {
    let Some(path) = std::env::var_os("VOLSIFT_TEST_CARGO_LOCK") else {
        return;
    };
    let file = File::options().read(true).write(true).open(path).unwrap();
    rfs::fcntl_lock(&file, FlockOperation::NonBlockingLockExclusive).unwrap();
    println!("CARGO_LOCK_READY");
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn rejects_another_process_cargo_lock() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::SystemTime,
    };

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("target");
    fixture(&root);
    let old = SystemTime::now() - Duration::from_secs(48 * 3600);
    for path in [
        &root,
        &root.join("CACHEDIR.TAG"),
        &root.join(".rustc_info.json"),
        &root.join("debug/.cargo-lock"),
    ] {
        File::open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(old))
            .unwrap();
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "cargo_temp::tests::holds_cargo_lock_in_child_process",
            "--nocapture",
        ])
        .env("VOLSIFT_TEST_CARGO_LOCK", root.join("debug/.cargo-lock"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let ready = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains("CARGO_LOCK_READY"));
    let result = check_idle(&root);
    let _ = child.kill();
    let _ = child.wait();
    assert!(ready);
    assert!(result.is_err());
}
