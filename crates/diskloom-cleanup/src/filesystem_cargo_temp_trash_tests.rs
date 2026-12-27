// Exercise the single-item Trash path with a cross-directory Cargo hard link.

use super::*;
use crate::filesystem::plan::cargo_temp_tests::{Fixture as CargoFixture, age_tree};
use std::time::{Duration, SystemTime};

fn exercise(native: bool) {
    let f = CargoFixture::new();
    let source = f.root.join("debug/build");
    let shared = f.root.join("debug/incremental/shared");
    fs::hard_link(source.join("crate/output"), &shared).unwrap();
    age_tree(&f.root, SystemTime::now() - Duration::from_secs(48 * 3600));
    let before = fs::metadata(&source).unwrap();
    let shared_before = fs::metadata(&shared).unwrap();
    let findings = f.findings();
    let index = findings
        .iter()
        .position(|finding| finding.path == source)
        .unwrap();
    let plan = CleanupPlan::build(
        Some(&f.root),
        2,
        CleanupReportState::Complete,
        &findings,
        &[index],
        CleanupDestination::SystemTrash,
    )
    .unwrap();
    let request = SystemTrashRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        plan,
    )
    .unwrap();
    let home = f.root.parent().unwrap();
    let config = ConfiguredJournalStore::open_local(home, true).unwrap();
    let mut backend = Backend {
        request: request.clone(),
        source: f.root.clone(),
        consent: FinalDecision::Approve,
        changed: false,
    };
    let mut session = CleanupSession::new(request.key().session_id).unwrap();
    let id = Uuid::new_v4();
    let cancel = CancellationToken::new();
    let report = if native {
        session
            .execute_system_trash(&config, id, &request, &mut backend, &cancel)
            .unwrap()
    } else {
        let destination = home.join("simulated-trash");
        execute_with(
            &mut session,
            &config,
            id,
            &request,
            &mut backend,
            &cancel,
            |path, _, _| {
                fs::rename(path, &destination).unwrap();
                Some(destination)
            },
        )
        .unwrap()
    };
    assert_eq!(
        report.state(),
        SystemTrashState::VerifiedMoved,
        "{report:?}"
    );
    let destination = report.reported_location().unwrap();
    let after = fs::metadata(&destination).unwrap();
    assert!(!source.exists());
    assert_eq!((after.dev(), after.ino()), (before.dev(), before.ino()));
    let shared_after = fs::metadata(&shared).unwrap();
    assert_eq!(
        (shared_after.dev(), shared_after.ino()),
        (shared_before.dev(), shared_before.ino())
    );
    assert_eq!(
        fs::metadata(destination.join("crate/output"))
            .unwrap()
            .ino(),
        shared_after.ino()
    );
    assert_eq!(fs::read(&shared).unwrap(), b"abc");
    assert_eq!(
        SystemTrashReport::inspect_existing(&config, id).unwrap(),
        report
    );
}

#[test]
fn simulated_cargo_trash_preserves_the_other_hard_link() {
    exercise(false);
}

pub(super) fn native() {
    exercise(true);
}
