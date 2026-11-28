use std::fs;
use std::path::{Path, PathBuf};

use dsh_backend_parity::{
    BackendAdapter, Corpus, FixtureError, GOLDENS, Input, Probe, Replay, ReplayRequest, Status,
};
use serde_json::{Value, json};

struct Adapter<F>(F);

impl<F> BackendAdapter for Adapter<F>
where
    F: FnMut(ReplayRequest<'_>) -> Result<Replay, String>,
{
    fn replay(&mut self, request: ReplayRequest<'_>) -> Result<Replay, String> {
        (self.0)(request)
    }
}

fn corpus() -> Corpus {
    Corpus::load(GOLDENS).expect("valid backend golden fixtures")
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

#[test]
fn sources_exist_and_name_the_typescript_test_or_snapshot_scenario() {
    for case in corpus().cases() {
        let source = repo().join(&case.source.file);
        let witness = match case.input {
            Input::RestoreRecordedJsonl => {
                assert!(source.is_file(), "{}", source.display());
                source.with_file_name("snapshot.yml")
            }
            _ => source,
        };
        let text = fs::read_to_string(&witness).unwrap_or_else(|error| {
            panic!("{}: {error}", witness.display());
        });
        assert!(
            text.contains(&case.source.test),
            "{}: {}",
            witness.display(),
            case.source.test
        );
    }
}

#[test]
fn recorded_retry_projection_matches_the_committed_jsonl() {
    let corpus = corpus();
    let case = corpus
        .cases()
        .iter()
        .find(|case| case.id == "v4-empty-response-retry")
        .unwrap();
    let fixture_status =
        case.check(&mut Adapter(|request: ReplayRequest<'_>| {
            let log = fs::read_to_string(repo().join(&request.source.file)).unwrap();
            let mut lines = log
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap());
            let header = lines.next().unwrap();
            assert_eq!(header["type"], "session");
            let events: Vec<_> = lines.collect();
            let by_type = |kind: &str| {
                let mut matches = events.iter().filter(|event| event["type"] == kind);
                let event = matches.next().unwrap();
                assert!(matches.next().is_none(), "multiple {kind} events");
                &event["data"]
            };
            let retry = by_type("llm/retry");
            let started = by_type("llm/retry-started");
            let matches = ["retryId", "turn", "step", "retry"]
                .iter()
                .all(|key| retry.get(*key).is_some() && retry[*key] == started[*key]);
            Ok(Replay::Observed(
            [(Probe::Recorded, json!({
                "format_version": header["version"],
                "event_types": events.iter().map(|event| &event["type"]).collect::<Vec<_>>(),
                "retry_failure": retry["failure"],
                "retry_ordinal": retry["retry"],
                "started_matches_retry": matches,
                "turn_reason": by_type("turn/end")["reason"],
            }))]
            .into(),
        ))
        }));
    assert_eq!(fixture_status, Status::Passed);
}

#[test]
fn invalid_version_duplicate_id_and_nondense_trace_are_rejected() {
    let mut fixture: Value = serde_json::from_str(GOLDENS).unwrap();
    fixture["schema_version"] = json!(2);
    assert!(matches!(
        Corpus::load(&fixture.to_string()),
        Err(FixtureError::Version(2))
    ));
    fixture["schema_version"] = json!(1);
    let cases = fixture["cases"].as_array_mut().unwrap();
    cases.push(cases[0].clone());
    assert!(matches!(
        Corpus::load(&fixture.to_string()),
        Err(FixtureError::Invalid(error)) if error.contains("duplicate")
    ));
    let cases = fixture["cases"].as_array_mut().unwrap();
    cases.pop();
    let stream = cases
        .iter_mut()
        .find(|case| case["id"] == "live-and-durable-stream")
        .unwrap();
    stream["expected"]["frame_revisions"][0] = json!(0);
    assert!(matches!(
        Corpus::load(&fixture.to_string()),
        Err(FixtureError::Invalid(error)) if error.contains("FrameRevisions")
    ));
}

#[test]
fn replay_distinguishes_pending_from_missing_mismatched_and_failed() {
    for case in corpus().cases() {
        let mut no_backend = Adapter(|_: ReplayRequest<'_>| {
            Ok(Replay::Pending(
                "no native backend adapter registered".into(),
            ))
        });
        let status = case.check(&mut no_backend);
        assert_eq!(
            status,
            Status::Pending("no native backend adapter registered".into())
        );
        println!("{}: {status:?}", case.id);
    }
    let corpus = corpus();
    let case = corpus
        .cases()
        .iter()
        .find(|case| case.id == "simple-turn-order")
        .unwrap();
    let mismatch = case.check(&mut Adapter(|request: ReplayRequest<'_>| {
        assert!(request.probes.contains(&Probe::Boundaries));
        Ok(Replay::Observed(
            [(Probe::Boundaries, json!(["turn/start", "turn/end"]))].into(),
        ))
    }));
    assert!(matches!(
        mismatch,
        Status::Failed(errors) if errors.iter().any(|error| error.starts_with("Boundaries: expected"))
            && errors.iter().any(|error| error == "AssistantUsage: observation missing")
    ));
    assert_eq!(
        case.check(&mut Adapter(|_: ReplayRequest<'_>| Err(
            "backend crashed".into()
        ))),
        Status::Failed(vec!["adapter failed: backend crashed".into()])
    );
}

#[test]
fn roundtrip_compares_restored_events_including_nested_stream_payloads() {
    let corpus = corpus();
    let case = corpus
        .cases()
        .iter()
        .find(|case| case.id == "jsonl-assistant-roundtrip")
        .unwrap();
    let echo = |request: ReplayRequest<'_>, change_stream| {
        let Input::JsonlRoundtrip { events, .. } = request.input else {
            panic!("expected JSONL roundtrip");
        };
        let mut events = events.clone();
        if change_stream {
            events[2]["data"]["stream"][0]["texts"][1] = json!("lost");
        }
        Ok(Replay::Observed(
            [(Probe::RestoreExactEvents, json!(events))].into(),
        ))
    };
    assert_eq!(
        case.check(&mut Adapter(|request: ReplayRequest<'_>| echo(
            request, false
        ))),
        Status::Passed
    );
    assert!(matches!(
        case.check(&mut Adapter(|request: ReplayRequest<'_>| echo(request, true))),
        Status::Failed(errors) if errors[0].starts_with("RestoreExactEvents: expected")
    ));
}
