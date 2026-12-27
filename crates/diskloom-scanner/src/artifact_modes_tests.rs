use super::*;

#[test]
fn project_markers_and_modes_work_without_a_tree() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for dir in [
        "js/node_modules",
        "rust/target",
        "gradle/.gradle",
        "fake/target",
    ] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("file"), b"123").unwrap();
    }
    fs::write(root.join("js/package.json"), b"").unwrap();
    fs::write(root.join("rust/Cargo.toml"), b"").unwrap();
    fs::write(root.join("gradle/settings.gradle.kts"), b"").unwrap();
    fs::create_dir(root.join("fake/Cargo.toml")).unwrap();
    let request = ScanRequest::new(vec![root.clone()]);
    for mode in [
        ArtifactScan::Quick,
        ArtifactScan::One(root.join("rust/target")),
        ArtifactScan::All,
    ] {
        let mut findings = Vec::new();
        scan_artifacts_with_tree(
            &request,
            &ScanControl::new(),
            TreeLimits {
                max_nodes: 0,
                ..TreeLimits::default()
            },
            &mode,
            |event| {
                if let ScanEvent::Finding(finding) = event {
                    findings.push(finding);
                }
            },
        )
        .unwrap();
        assert_eq!(findings.len(), 3);
        for finding in findings {
            let measured = matches!(&mode, ArtifactScan::All)
                || matches!(&mode, ArtifactScan::One(path) if path == &finding.path);
            assert_eq!(finding.artifact_pending(), !measured);
            if measured {
                assert_eq!(finding.bytes, 3);
            }
        }
    }
}
