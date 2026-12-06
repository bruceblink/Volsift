//! Existing CLI JSON event contract must not acquire tree-only fields.
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        // Only the fresh test-owned fixture is removed.
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn cli_json_remains_legacy_candidate_only() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("diskloom-cli-usage-{}-{stamp}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let fixture = Fixture(path);
    fs::create_dir(fixture.0.join(".cache")).unwrap();
    fs::write(fixture.0.join(".cache/file"), b"abcd").unwrap();
    fs::write(fixture.0.join("ordinary"), b"123456").unwrap();
    let root = fixture.0.canonicalize().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_diskloom-cli"))
        .arg("scan")
        .arg("--json")
        .arg(&root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let actual: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(actual.len(), 3);
    assert_eq!(actual[0]["type"], "started");
    assert_eq!(actual[1]["type"], "finding");
    assert_eq!(actual[1]["bytes"], 4);
    assert_eq!(actual[2]["type"], "completed");
    assert_eq!(actual[2]["entries"], 3);
    assert_eq!(actual[2]["findings"], 1);
    let mut expected = Vec::new();
    let _ = diskloom_scanner::scan_with_tree(
        &diskloom_core::ScanRequest::new(vec![root]),
        &diskloom_scanner::ScanControl::new(),
        diskloom_core::usage::TreeLimits::default(),
        |event| expected.push(serde_json::to_value(event).unwrap()),
    )
    .unwrap();
    assert_eq!(actual, expected);
}
