use super::super::super::tests::Fixture;
use super::*;

#[derive(Default)]
struct FaultSink {
    bytes: Vec<u8>,
    fail_after: Option<usize>,
    calls: usize,
}

impl Sink for FaultSink {
    fn append(&mut self, bytes: &[u8]) -> Result<(), JournalError> {
        self.calls += 1;
        if let Some(count) = self.fail_after.take() {
            self.bytes
                .extend_from_slice(&bytes[..count.min(bytes.len())]);
            return Err(JournalError::PersistenceUncertain);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

fn history() -> (Fixture, JournalReport, RestoreManifest) {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    drop(writer);
    let historical = f.read().unwrap();
    let manifest = RestoreManifest {
        operation_id: historical.operation_id(),
        journal_sha256: historical.historical_sha256.clone().unwrap(),
        review_request_id: Uuid::new_v4(),
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
        item: historical.manifest.items[0].clone(),
        metadata_sha256: "a".repeat(64),
        continuation: None,
    };
    (f, historical, manifest)
}

#[test]
fn restore_intent_and_result_append_failures_poison_writer() {
    let (_fixture, historical, manifest) = history();
    for fail_result in [false, true] {
        for count in [0, 7, usize::MAX] {
            let mut recorder =
                RestoreRecorder::create(FaultSink::default(), manifest.clone(), &historical)
                    .unwrap();
            if fail_result {
                recorder.append(RestoreEvent::Intent).unwrap();
            }
            recorder.sink.fail_after = Some(count);
            let result = if fail_result {
                recorder.append(RestoreEvent::Result {
                    outcome: RestoreOutcome::ObservedRestored,
                })
            } else {
                recorder.append(RestoreEvent::Intent)
            };
            assert!(matches!(result, Err(JournalError::PersistenceUncertain)));
            let calls = recorder.sink.calls;
            assert!(matches!(
                recorder.append(RestoreEvent::Intent),
                Err(JournalError::PersistenceUncertain)
            ));
            assert!(matches!(
                recorder.append(RestoreEvent::Result {
                    outcome: RestoreOutcome::Unknown,
                }),
                Err(JournalError::PersistenceUncertain)
            ));
            assert_eq!(recorder.sink.calls, calls);
            let reopened = read_restore(&recorder.sink.bytes, &historical);
            match (fail_result, count) {
                (false, 0) => assert_eq!(
                    reopened.unwrap().state(),
                    RestoreState::InterruptedBeforeIntent
                ),
                (false, usize::MAX) | (true, 0) => {
                    assert_eq!(reopened.unwrap().state(), RestoreState::Uncertain)
                }
                (true, usize::MAX) => {
                    assert_eq!(reopened.unwrap().state(), RestoreState::Restored)
                }
                _ => assert!(matches!(reopened, Err(JournalError::InvalidLog))),
            }
        }
    }
}

#[test]
fn restore_replay_refuses_unbound_malformed_and_out_of_order_records() {
    let (_fixture, historical, manifest) = history();
    let mut recorder =
        RestoreRecorder::create(FaultSink::default(), manifest.clone(), &historical).unwrap();
    assert!(matches!(
        recorder.append(RestoreEvent::Result {
            outcome: RestoreOutcome::ObservedRestored,
        }),
        Err(JournalError::InvalidTransition)
    ));
    let (wrong_order, _) = frame(&RestoreRecord {
        version: 1,
        sequence: 1,
        previous: Some(recorder.previous.clone()),
        event: RestoreEvent::Result {
            outcome: RestoreOutcome::ObservedRestored,
        },
    })
    .unwrap();
    let mut invalid = recorder.sink.bytes.clone();
    invalid.extend_from_slice(&wrong_order);
    assert!(matches!(
        read_restore(&invalid, &historical),
        Err(JournalError::InvalidLog)
    ));
    recorder.append(RestoreEvent::Intent).unwrap();
    assert!(matches!(
        recorder.append(RestoreEvent::Intent),
        Err(JournalError::InvalidTransition)
    ));
    recorder
        .append(RestoreEvent::Result {
            outcome: RestoreOutcome::Unknown,
        })
        .unwrap();
    assert!(matches!(
        recorder.append(RestoreEvent::Result {
            outcome: RestoreOutcome::ObservedRestored,
        }),
        Err(JournalError::InvalidTransition)
    ));
    assert_eq!(
        read_restore(&recorder.sink.bytes, &historical)
            .unwrap()
            .state(),
        RestoreState::Uncertain
    );
    let mut corrupt = recorder.sink.bytes.clone();
    corrupt[0] ^= 1;
    assert!(matches!(
        read_restore(&corrupt, &historical),
        Err(JournalError::InvalidLog)
    ));
    assert!(matches!(
        read_restore(
            &recorder.sink.bytes[..recorder.sink.bytes.len() - 1],
            &historical
        ),
        Err(JournalError::InvalidLog)
    ));
    let mut wrong = manifest;
    wrong.item.bytes += 1;
    assert!(matches!(
        RestoreRecorder::create(FaultSink::default(), wrong, &historical),
        Err(JournalError::InvalidLog)
    ));
}
