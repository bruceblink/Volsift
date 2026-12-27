//! An isolated temporary Cargo root for the real journal and execution tests.

use super::*;

pub(super) fn fixture() -> Fixture {
    let cargo = super::super::super::cargo_temp_tests::Fixture::new();
    let source = cargo.root.clone();
    let quarantine = cargo.quarantine.clone();
    let store = source.parent().unwrap().join("journal");
    for path in [
        &store,
        &store.with_file_name("archive"),
        &store.with_file_name("archive-index"),
    ] {
        stdfs::DirBuilder::new().mode(0o700).create(path).unwrap();
    }
    let plan = cargo.plan(&cargo.findings());
    let prepared = cargo.inspect(plan.clone()).unwrap();
    let grant: diskloom_access::GrantRef = serde_json::from_value(serde_json::json!({
        "id": "f47ac10b-58cc-4372-a567-0e02b2c3d479", "generation": 1
    }))
    .unwrap();
    let request = CleanupRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        grant,
        plan,
    )
    .unwrap();
    Fixture {
        _temp: cargo._temp,
        source,
        quarantine,
        store,
        prepared,
        request,
        id: Uuid::new_v4(),
    }
}
