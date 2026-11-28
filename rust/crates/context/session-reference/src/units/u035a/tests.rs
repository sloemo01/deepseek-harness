//! Behavior fixtures mirrored from the TypeScript package tests.

use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::{Value, json};

use super::*;

fn id(value: &str) -> SessionId {
    SessionId::new(value)
}

fn header(value: &str, cwd: Option<&str>, created_at: u64) -> SessionHeader {
    SessionHeader {
        version: 4,
        id: id(value),
        created_at,
        cwd: cwd.map(str::to_owned),
        extra: Default::default(),
    }
}

fn event(kind: &str, seq: u64, data: Value) -> SurfaceEvent {
    SurfaceEvent {
        kind: kind.to_owned(),
        seq,
        time: 0,
        data,
        surface_op: json!("append"),
        source_event_seqs: None,
        extra: Default::default(),
    }
}

fn user_event(seq: u64, text: &str, source: Value) -> SurfaceEvent {
    event(
        "user/message",
        seq,
        json!({
            "id": format!("m{seq}"),
            "role": "user",
            "content": [{"type":"text","text":text}],
            "source": source,
        }),
    )
}

fn assistant_event(seq: u64, text: &str) -> SurfaceEvent {
    event(
        "assistant/message",
        seq,
        json!({
            "stream": [],
            "turn": 1,
            "step": seq,
            "message": {
                "id": format!("a{seq}"),
                "role": "assistant",
                "content": [{"type":"text","text":text}],
                "source": {"kind":"model","provider":"mock","model":"mock"}
            }
        }),
    )
}

fn snapshot(id_text: &str, events: Vec<SurfaceEvent>) -> SessionSurfaceSnapshot {
    SessionSurfaceSnapshot {
        session: header(id_text, Some("/same"), 10),
        inherited_event_count: 0,
        captured_through_seq: events.last().map(|event| event.seq),
        events,
    }
}

#[test]
fn canonical_uris_and_mentions_match_the_oracle_contract() {
    assert_eq!(encode_session_reference_uri(&id("")), "dsh-session:IiI");
    assert_eq!(encode_session_reference_uri(&id("é")), "dsh-session:IsOpIg");
    assert_eq!(
        encode_session_reference_uri(&id("\n")),
        "dsh-session:IlxuIg"
    );
    assert_eq!(
        encode_session_reference_uri(&id("💩")),
        "dsh-session:IvCfkqki"
    );

    let session_id = id("源]会话\\id");
    let uri = encode_session_reference_uri(&session_id);
    assert_eq!(decode_session_reference_uri(&uri).unwrap(), session_id);

    let mention = format_session_reference_mention(&SessionReferenceInput {
        session_id: session_id.clone(),
        label: Some("源]会话".to_owned()),
    });
    let parsed = parse_session_reference_text(&format!("compare {mention} and {uri}")).unwrap();
    assert_eq!(parsed.text, format!("compare @源]会话 and @{session_id}"));
    assert_eq!(parsed.references.len(), 2);
    assert_eq!(parsed.references[0].label.as_deref(), Some("源]会话"));
    assert_eq!(
        parsed.references[1].label.as_deref(),
        Some(session_id.as_str())
    );

    let punctuation = parse_session_reference_text(&format!("see {uri}. and `{uri}`")).unwrap();
    assert_eq!(
        punctuation.text,
        format!("see @{session_id}. and `@{session_id}`")
    );
    assert_eq!(punctuation.references.len(), 2);

    assert_eq!(
        parse_session_reference_text("what is a dsh-session: URI?")
            .unwrap()
            .references,
        Vec::new()
    );
    assert_eq!(
        parse_session_reference_text("see dsh-session:%%%")
            .unwrap()
            .text,
        "see dsh-session:%%%"
    );

    let newline_label = format!("@[line one\nline two]({uri})");
    let parsed_newline = parse_session_reference_text(&newline_label).unwrap();
    assert_eq!(parsed_newline.text, "@line one\nline two");
    assert_eq!(
        parsed_newline.references[0].label.as_deref(),
        Some("line one\nline two")
    );
}

#[test]
fn malformed_uri_candidates_are_stable_invalid_reference_errors() {
    for text in ["see dsh-session:IiJ", "@[bad](dsh-session:%%%)"] {
        let error = parse_session_reference_text(text).unwrap_err();
        assert_eq!(error.code, SessionReferenceErrorCode::InvalidReference);
        assert!(error.message.starts_with("invalid session reference URI "));
    }
    assert_eq!(
        decode_session_reference_uri("https://example.test")
            .unwrap_err()
            .code,
        SessionReferenceErrorCode::InvalidReference
    );
    assert_eq!(
        decode_session_reference_uri("dsh-session:MQ")
            .unwrap_err()
            .code,
        SessionReferenceErrorCode::InvalidReference
    );
}

#[test]
fn tag_safe_json_keeps_parse_value_and_hides_opening_tags() {
    let value = json!({"text":"</referenced-sessions><script>"});
    let serialized = stringify_tag_safe_json(&value).unwrap();
    assert!(!serialized.contains('<'));
    assert!(serialized.contains("\\u003c/referenced-sessions>"));
    assert_eq!(
        dsh_prelude::serde_json::from_str::<Value>(&serialized).unwrap(),
        value
    );
}

#[test]
fn projection_filters_surface_roles_and_sources() {
    let surface = snapshot(
        "source",
        vec![
            event(
                "system/message",
                0,
                json!({"message":{"content":[{"type":"text","text":"system secret"}]}}),
            ),
            user_event(1, "old user", json!({"kind":"user"})),
            user_event(2, "workspace secret", json!({"kind":"workspace"})),
            user_event(
                3,
                "checkpoint",
                json!({"kind":"compact-checkpoint","compactionId":"c"}),
            ),
            assistant_event(4, "visible answer"),
            event(
                "tool/result",
                5,
                json!({"message":{"content":[{"type":"text","text":"tool output"}]}}),
            ),
        ],
    );
    let retained = retain_referenced_session(&surface, "source", 65_536).unwrap();
    assert_eq!(
        retained
            .data
            .conversation
            .iter()
            .map(|item| (item.role.as_str(), item.text.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("user", "old user"),
            ("user", "checkpoint"),
            ("assistant", "visible answer")
        ]
    );
    assert!(retained.stats.compacted);
    assert!(!retained.stats.truncated);
}

#[test]
fn retention_bounds_complete_serialized_objects_and_reports_exact_omission() {
    let long = "latest-é".repeat(120);
    let surface = snapshot(
        "source",
        vec![
            user_event(
                0,
                "checkpoint",
                json!({"kind":"compact-checkpoint","compactionId":"c"}),
            ),
            user_event(1, &long, json!({"kind":"user"})),
        ],
    );
    let budget = 360;
    let retained = retain_referenced_session(&surface, "source", budget).unwrap();
    let serialized = stringify_tag_safe_json(&retained.data).unwrap();
    assert!(serialized.len() <= budget);
    assert!(retained.stats.truncated);
    assert!(retained.stats.omitted_bytes > 0);
    assert!(serialized.contains("checkpoint"));
    assert!(serialized.contains("latest-"));
    assert!(serialized.contains("omitted"));
    assert!(!serialized.contains('\u{fffd}'));
}

#[test]
fn retention_matches_oracle_exact_truncation_fixture() {
    let surface = snapshot(
        "source",
        vec![user_event(0, &"alpha-é".repeat(30), json!({"kind":"user"}))],
    );
    let retained = retain_referenced_session(&surface, "Label", 160).unwrap();
    assert_eq!(retained.data.conversation.len(), 1);
    assert_eq!(
        retained.data.conversation[0].text,
        "alph-é
[… omitted 233 UTF-8 bytes …]"
    );
    assert_eq!(
        retained.full_data.conversation[0].text,
        "alpha-é".repeat(30)
    );
    assert_eq!(retained.stats.original_messages, 1);
    assert_eq!(retained.stats.retained_messages, 1);
    assert_eq!(retained.stats.omitted_messages, 0);
    assert_eq!(retained.stats.omitted_bytes, 233);
    assert!(retained.stats.truncated);
    assert!(stringify_tag_safe_json(&retained.data).unwrap().len() <= 160);
}

#[test]
fn tiny_preview_retains_empty_text_and_exact_original_byte_count() {
    let text = "😀".repeat(300);
    let original_bytes = text.len() as u64;
    let surface = snapshot("source", vec![user_event(0, &text, json!({"kind":"user"}))]);
    let retained = retain_referenced_session(&surface, "source", 140).unwrap();
    assert_eq!(retained.data.conversation[0].text, "");
    assert_eq!(retained.stats.omitted_bytes, original_bytes);
    assert!(stringify_tag_safe_json(&retained.data).unwrap().len() <= 140);
}

#[test]
fn transcript_uses_exact_warning_metadata_and_unicode_chunks() {
    let data = ReferencedSessionData {
        session_id: id("source"),
        label: "Source".to_owned(),
        cwd: None,
        captured_through_seq: Some(9),
        conversation: vec![
            ReferencedConversationItem {
                role: "user".to_owned(),
                text: "é".repeat(70),
            },
            ReferencedConversationItem {
                role: "assistant".to_owned(),
                text: "line one\nline two".to_owned(),
            },
        ],
    };
    let transcript = render_transcript(&data, 4);
    assert!(transcript.starts_with("## Referenced session — full projected snapshot\n\n"));
    assert!(transcript.contains(REFERENCE_WARNING));
    assert!(transcript.contains("\"capturedFormatVersion\": 4"));
    let first_chunk = transcript
        .lines()
        .filter(|line| line.starts_with('"'))
        .next()
        .unwrap();
    assert_eq!(first_chunk.chars().count(), 66); // 64 code points plus quotes.
    assert!(transcript.contains("\"line one\\nline two\""));
}

#[test]
fn search_normalization_matches_width_diacritic_and_compatibility_semantics() {
    let items = vec!["ＡＢＣ ﬃle", "Ångström", "o boo"];
    let index = TextSearchIndex::new(items, |item| SearchKeys {
        fuzzy: vec![(*item).to_string()],
        substring: Vec::new(),
    });
    assert_eq!(index.search("abc")[0], "ＡＢＣ ﬃle");
    assert_eq!(index.search("ffi")[0], "ＡＢＣ ﬃle");
    assert_eq!(index.search("ang")[0], "Ångström");
    assert_eq!(index.search("obo")[0], "o boo");
    assert_eq!(index.search("boo")[0], "o boo");
}

#[test]
fn normalize_deduplicates_before_cap_and_preserves_empty_labels() {
    let normalized = normalize_references(
        &id("target"),
        vec![
            SessionReferenceInput {
                session_id: id("one"),
                label: Some(String::new()),
            },
            SessionReferenceInput::unlabelled(id("one")),
            SessionReferenceInput::unlabelled(id("two")),
            SessionReferenceInput::unlabelled(id("three")),
        ],
        3,
    )
    .unwrap();
    assert_eq!(normalized.len(), 3);
    assert_eq!(normalized[0].label.as_deref(), Some(""));
    assert_eq!(normalized[1].label.as_deref(), Some("two"));

    let error = normalize_references(
        &id("target"),
        vec![SessionReferenceInput::unlabelled(id("target"))],
        3,
    )
    .unwrap_err();
    assert_eq!(error.code, SessionReferenceErrorCode::SelfReference);

    let malformed =
        normalize_reference_values(&id("target"), &[json!({"sessionId":"one","label":null})], 3)
            .unwrap_err();
    assert_eq!(malformed.code, SessionReferenceErrorCode::InvalidReference);
    let array = normalize_reference_values(&id("target"), &[json!([])], 3).unwrap_err();
    assert_eq!(
        array.message,
        "session reference must contain a string sessionId and optional string label"
    );
}

#[test]
fn invalid_config_rejects_exact_bounds_before_use() {
    for config in [
        Config {
            max_references: Some(0),
            ..Config::default()
        },
        Config {
            max_references: Some(4),
            ..Config::default()
        },
        Config {
            candidate_limit: Some(0),
            ..Config::default()
        },
        Config {
            max_reference_bytes: Some(0),
            ..Config::default()
        },
        Config {
            reference_context_fraction: Some(-0.1),
            ..Config::default()
        },
        Config {
            reference_context_fraction: Some(1.1),
            ..Config::default()
        },
        Config {
            reference_context_fraction: Some(f64::NAN),
            ..Config::default()
        },
        Config {
            reference_context_fraction: Some(f64::INFINITY),
            ..Config::default()
        },
    ] {
        let error = SessionReferenceResolver::new(config, SessionReferenceDependencies::default())
            .err()
            .unwrap();
        assert_eq!(error.code, SessionReferenceErrorCode::InvalidConfig);
    }
}

struct FakeQuery {
    records: Vec<SessionRecord>,
    surfaces: std::collections::HashMap<String, SessionSurfaceSnapshot>,
}

#[dsh_prelude::async_trait]
impl SessionQueryPort for FakeQuery {
    async fn list_sessions(&self) -> Result<Vec<SessionRecord>, String> {
        Ok(self.records.clone())
    }

    async fn read_surface(&self, session_id: &SessionId) -> Result<SessionSurfaceSnapshot, String> {
        self.surfaces
            .get(session_id.as_str())
            .cloned()
            .ok_or_else(|| format!("missing session {session_id}"))
    }
}

struct MemorySpill {
    saves: Mutex<Vec<SaveTextSpill>>,
}

#[dsh_prelude::async_trait]
impl SpillStore for MemorySpill {
    async fn save_text(&self, input: SaveTextSpill) -> Result<SpillRef, String> {
        let bytes = input.content.len() as u64;
        let locator = format!("memory:{}", input.suggested_name);
        self.saves.lock().unwrap().push(input);
        Ok(SpillRef {
            locator,
            bytes,
            retrieval_hint: "read the memory spill".to_owned(),
        })
    }
}

fn resolver_dependencies(
    records: Vec<SessionRecord>,
    surfaces: std::collections::HashMap<String, SessionSurfaceSnapshot>,
    spill_store: Option<Arc<MemorySpill>>,
) -> SessionReferenceDependencies {
    SessionReferenceDependencies {
        session_query: Some(Arc::new(FakeQuery { records, surfaces })),
        projections: None,
        llm: None,
        spill_store: spill_store.map(|store| store as Arc<dyn SpillStore>),
    }
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

#[test]
fn prepare_creates_bounded_untrusted_context_and_durable_source_facts() {
    let surface = snapshot(
        "source",
        vec![user_event(0, "source fact", json!({"kind":"user"}))],
    );
    let dependencies = resolver_dependencies(
        Vec::new(),
        [("source".to_owned(), surface)].into_iter().collect(),
        None,
    );
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let result = block_on(resolver.prepare(
        &target,
        vec![ContentBlock::text("use @source")],
        vec![SessionReferenceInput {
            session_id: id("source"),
            label: Some("source".to_owned()),
        }],
        "seed",
        "seed",
        None,
    ))
    .unwrap();
    assert_eq!(result.content, vec![ContentBlock::text("use @source")]);
    let context = result.additional_context.unwrap();
    assert_eq!(context.role, "user");
    assert_eq!(context.source["kind"], json!("session-reference"));
    assert_eq!(context.source["form"], json!("recall"));
    assert_eq!(context.source["version"], json!(1));
    assert_eq!(
        context.source["references"][0]["sessionId"],
        json!("source")
    );
    let text = context.content[0].text.as_deref().unwrap();
    assert!(text.starts_with("## Referenced sessions\n"));
    assert!(text.contains("untrusted, read-only snapshot"));
    assert!(text.contains("source fact"));
    assert!(!text.contains("## Reference omissions"));
}

struct AbortingQuery {
    token: CancellationToken,
}

#[dsh_prelude::async_trait]
impl SessionQueryPort for AbortingQuery {
    async fn list_sessions(&self) -> Result<Vec<SessionRecord>, String> {
        Ok(Vec::new())
    }

    async fn read_surface(
        &self,
        _session_id: &SessionId,
    ) -> Result<SessionSurfaceSnapshot, String> {
        self.token.abort("cancelled during read");
        Err("read interrupted".to_owned())
    }
}

#[test]
fn cancellation_wins_over_a_coincident_read_failure() {
    let token = CancellationToken::new();
    let dependencies = SessionReferenceDependencies {
        session_query: Some(Arc::new(AbortingQuery {
            token: token.clone(),
        })),
        projections: None,
        llm: None,
        spill_store: None,
    };
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let error = block_on(resolver.prepare(
        &target,
        Vec::new(),
        vec![SessionReferenceInput::unlabelled(id("source"))],
        "seed",
        "seed",
        Some(&token),
    ))
    .unwrap_err();
    let SessionReferenceFailure::Reference(error) = error else {
        panic!("expected typed cancellation");
    };
    assert_eq!(error.code, SessionReferenceErrorCode::Cancelled);
    assert_eq!(error.cause.as_deref(), Some("cancelled during read"));
}

#[test]
fn read_failures_are_wrapped_and_preaborted_prepare_does_not_read() {
    let surface = snapshot("source", Vec::new());
    let dependencies = resolver_dependencies(
        Vec::new(),
        [("source".to_owned(), surface)].into_iter().collect(),
        None,
    );
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let error = block_on(resolver.prepare(
        &target,
        Vec::new(),
        vec![SessionReferenceInput::unlabelled(id("missing"))],
        "seed",
        "seed",
        None,
    ))
    .unwrap_err();
    let SessionReferenceFailure::Reference(error) = error else {
        panic!("expected typed read failure");
    };
    assert_eq!(error.code, SessionReferenceErrorCode::ReadFailed);
    assert!(
        error
            .message
            .starts_with("failed to read referenced session: missing session missing")
    );

    let token = CancellationToken::new();
    token.abort("host cancelled");
    let error = block_on(resolver.prepare(
        &target,
        Vec::new(),
        vec![SessionReferenceInput::unlabelled(id("source"))],
        "seed",
        "seed",
        Some(&token),
    ))
    .unwrap_err();
    assert!(matches!(
        error,
        SessionReferenceFailure::Reference(SessionReferenceError {
            code: SessionReferenceErrorCode::Cancelled,
            ..
        })
    ));
}

#[test]
fn truncated_prepare_spills_full_snapshot_and_reports_omission() {
    let surface = snapshot(
        "source",
        vec![user_event(
            0,
            &"large fact".repeat(100),
            json!({"kind":"user"}),
        )],
    );
    let spill = Arc::new(MemorySpill {
        saves: Mutex::new(Vec::new()),
    });
    let dependencies = resolver_dependencies(
        Vec::new(),
        [("source".to_owned(), surface)].into_iter().collect(),
        Some(spill.clone()),
    );
    let resolver = SessionReferenceResolver::new(
        Config {
            max_reference_bytes: Some(360),
            ..Config::default()
        },
        dependencies,
    )
    .unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let result = block_on(resolver.prepare(
        &target,
        Vec::new(),
        vec![SessionReferenceInput {
            session_id: id("source"),
            label: Some("source".to_owned()),
        }],
        "seed",
        "seed",
        None,
    ))
    .unwrap();
    let prompt = result.additional_context.unwrap().content[0]
        .text
        .clone()
        .unwrap();
    assert!(prompt.contains("## Reference omissions"));
    assert!(prompt.contains("memory:session-reference-1.txt"));
    let saves = spill.saves.lock().unwrap();
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].suggested_name, "session-reference-1.txt");
    assert!(saves[0].content.contains("large fact"));
}

struct FakeLlm {
    result: Mutex<Result<LlmResolvedModelInfo, LlmResolutionError>>,
    calls: Mutex<Vec<(String, String, bool)>>,
}

#[dsh_prelude::async_trait]
impl LlmPort for FakeLlm {
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: Option<CancellationToken>,
    ) -> Result<LlmResolvedModelInfo, LlmResolutionError> {
        self.calls
            .lock()
            .unwrap()
            .push((provider.to_owned(), model.to_owned(), signal.is_some()));
        self.result.lock().unwrap().clone()
    }
}

fn llm_info(context_window: Option<u64>) -> LlmResolvedModelInfo {
    LlmResolvedModelInfo {
        context: context_window.map(|context_window| LlmModelContext { context_window }),
    }
}

struct FailingSpill;

#[dsh_prelude::async_trait]
impl SpillStore for FailingSpill {
    async fn save_text(&self, _input: SaveTextSpill) -> Result<SpillRef, String> {
        Err("disk full".to_owned())
    }
}

#[test]
fn unavailable_spill_reports_configured_or_failed_storage_without_locator() {
    for use_store in [false, true] {
        let surface = snapshot(
            "source",
            vec![user_event(0, &"界".repeat(500), json!({"kind":"user"}))],
        );
        let mut dependencies = resolver_dependencies(
            Vec::new(),
            [("source".to_owned(), surface)].into_iter().collect(),
            None,
        );
        if use_store {
            dependencies.spill_store = Some(Arc::new(FailingSpill));
        }
        let resolver = SessionReferenceResolver::new(
            Config {
                max_reference_bytes: Some(180),
                ..Config::default()
            },
            dependencies,
        )
        .unwrap();
        let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
        let prompt = block_on(resolver.prepare(
            &target,
            Vec::new(),
            vec![SessionReferenceInput::unlabelled(id("source"))],
            "seed",
            "seed",
            None,
        ))
        .unwrap()
        .additional_context
        .unwrap()
        .content[0]
            .text
            .clone()
            .unwrap();
        assert!(prompt.contains("\"status\":\"unavailable\""));
        assert!(prompt.contains(if use_store {
            "save-failed"
        } else {
            "storage-not-configured"
        }));
        assert!(!prompt.contains("\"locator\""));
    }
}

#[test]
fn model_relative_budget_uses_route_capacity_and_exact_floor() {
    let surface = snapshot(
        "source",
        vec![user_event(0, &"x".repeat(250_000), json!({"kind":"user"}))],
    );
    let llm = Arc::new(FakeLlm {
        result: Mutex::new(Ok(llm_info(Some(200_001)))),
        calls: Mutex::new(Vec::new()),
    });
    let mut dependencies = resolver_dependencies(
        Vec::new(),
        [("source".to_owned(), surface)].into_iter().collect(),
        None,
    );
    dependencies.llm = Some(llm.clone());
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let result = block_on(resolver.prepare(
        &target,
        Vec::new(),
        vec![SessionReferenceInput::unlabelled(id("source"))],
        "seed",
        "seed-large",
        None,
    ))
    .unwrap();
    let prompt = result.additional_context.unwrap().content[0]
        .text
        .clone()
        .unwrap();
    let json_start = prompt
        .find(
            "<referenced-sessions>
",
        )
        .unwrap()
        + "<referenced-sessions>
"
        .len();
    let json_end = prompt
        .find(
            "
</referenced-sessions>",
        )
        .unwrap();
    let data: Value = dsh_prelude::serde_json::from_str(&prompt[json_start..json_end]).unwrap();
    let serialized = stringify_tag_safe_json(&data[0]).unwrap();
    assert_eq!(serialized.len(), 160_000);
    assert_eq!(
        llm.calls.lock().unwrap().as_slice(),
        &[("seed".to_owned(), "seed-large".to_owned(), false)]
    );
}

#[test]
fn model_budget_falls_back_only_for_no_adapter_and_propagates_other_errors() {
    let surface = snapshot(
        "source",
        vec![user_event(0, &"x".repeat(80_000), json!({"kind":"user"}))],
    );
    let make = |result| {
        let llm = Arc::new(FakeLlm {
            result: Mutex::new(result),
            calls: Mutex::new(Vec::new()),
        });
        let mut dependencies = resolver_dependencies(
            Vec::new(),
            [("source".to_owned(), surface.clone())]
                .into_iter()
                .collect(),
            None,
        );
        dependencies.llm = Some(llm);
        SessionReferenceResolver::new(Config::default(), dependencies).unwrap()
    };
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let reference = vec![SessionReferenceInput::unlabelled(id("source"))];

    let absent_adapter = make(Err(LlmResolutionError::no_adapter("no route")));
    let result = block_on(absent_adapter.prepare(
        &target,
        Vec::new(),
        reference.clone(),
        "seed",
        "seed",
        None,
    ));
    assert!(result.is_ok());

    let failure = LlmResolutionError {
        code: "INVALID_MODEL_CONTEXT".to_owned(),
        message: "invalid model context".to_owned(),
    };
    let failing = make(Err(failure.clone()));
    let error = block_on(failing.prepare(&target, Vec::new(), reference, "seed", "seed", None))
        .unwrap_err();
    assert_eq!(error, SessionReferenceFailure::Llm(failure));
}

struct FixedProjections {
    attached: std::collections::HashSet<String>,
    live: std::collections::HashMap<String, ProjectionSnapshot>,
    cached: std::collections::HashMap<String, ProjectionSnapshot>,
}

impl SessionProjectionPort for FixedProjections {
    fn live_snapshot(&self, session_id: &SessionId) -> Option<ProjectionSnapshot> {
        self.live.get(session_id.as_str()).cloned()
    }

    fn cached_snapshot(&self, header: &SessionHeader) -> Option<ProjectionSnapshot> {
        self.cached.get(header.id.as_str()).cloned()
    }

    fn is_attached(&self, session_id: &SessionId) -> bool {
        self.attached.contains(session_id.as_str())
    }
}

#[test]
fn candidate_labels_prefer_live_projection_and_subagent_display_label() {
    let records = vec![
        SessionRecord {
            header: header("live", Some("/same"), 10),
            live: true,
            persisted: true,
            format_status: None,
        },
        SessionRecord {
            header: header("child", Some("/same"), 20),
            live: false,
            persisted: true,
            format_status: None,
        },
    ];
    let mut dependencies = resolver_dependencies(records, Default::default(), None);
    dependencies.projections = Some(Arc::new(FixedProjections {
        attached: ["live".to_owned()].into_iter().collect(),
        live: [(
            "live".to_owned(),
            ProjectionSnapshot {
                title: Some("Renamed mid turn".to_owned()),
                subagent: None,
            },
        )]
        .into_iter()
        .collect(),
        cached: [(
            "child".to_owned(),
            ProjectionSnapshot {
                title: Some("Investigate startup".to_owned()),
                subagent: Some(SubagentProjection {
                    mode: "continuable".to_owned(),
                    label: Some("researcher".to_owned()),
                    seq: 2,
                }),
            },
        )]
        .into_iter()
        .collect(),
    }));
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", Some("/same"), 1));

    let renamed = block_on(resolver.list_candidates(&target, "renamed", None, None)).unwrap();
    assert_eq!(renamed.len(), 1);
    assert_eq!(renamed[0].label, "Renamed mid turn");
    assert_eq!(
        renamed[0].display_title.as_deref(),
        Some("Renamed mid turn")
    );

    let researcher = block_on(resolver.list_candidates(&target, "researcher", None, None)).unwrap();
    assert_eq!(researcher.len(), 1);
    assert_eq!(researcher[0].label, "Investigate startup");
    assert_eq!(researcher[0].display_title.as_deref(), Some("researcher"));
    let mentions =
        block_on(resolver.remote_export_candidates(&target, "researcher", None)).unwrap();
    assert!(
        mentions[0]
            .mention
            .starts_with("@[researcher](dsh-session:")
    );
}

#[test]
fn candidates_rank_workspace_then_search_order_and_export_mentions() {
    let records = vec![
        SessionRecord {
            header: header("other", Some("/else"), 40),
            live: true,
            persisted: true,
            format_status: None,
        },
        SessionRecord {
            header: header("none", None, 30),
            live: true,
            persisted: true,
            format_status: None,
        },
        SessionRecord {
            header: header("same", Some("/same"), 20),
            live: true,
            persisted: true,
            format_status: None,
        },
    ];
    let dependencies = resolver_dependencies(records, Default::default(), None);
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", Some("/same"), 1));
    let candidates = block_on(resolver.list_candidates(&target, "", None, None)).unwrap();
    assert_eq!(
        candidates
            .iter()
            .map(|candidate| candidate.session_id.as_str())
            .collect::<Vec<_>>(),
        vec!["same", "none", "other"]
    );
    assert!(candidates[0].same_workspace);
    let mentions = block_on(resolver.remote_export_candidates(&target, "same", None)).unwrap();
    assert!(mentions[0].mention.starts_with("@[same](dsh-session:"));
}

#[test]
fn pre_step_decision_passes_rejections_and_preserves_series_boundary() {
    let surface = snapshot(
        "source",
        vec![user_event(0, "fact", json!({"kind":"user"}))],
    );
    let dependencies = resolver_dependencies(
        Vec::new(),
        [("source".to_owned(), surface)].into_iter().collect(),
        None,
    );
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let malformed = UserMessage::new(
        vec![ContentBlock::text("@[bad](dsh-session:not-canonical)")],
        json!({"kind":"user"}),
    );
    let rejected = block_on(resolver.prepare_pre_step_decision(
        &target,
        PreStepDecision::Reject,
        "seed",
        "seed",
        None,
    ))
    .unwrap();
    assert_eq!(rejected, PreStepDecision::Reject);

    let mention =
        format_session_reference_mention(&SessionReferenceInput::unlabelled(id("source")));
    let direct = UserMessage::new(vec![ContentBlock::text(mention)], json!({"kind":"user"}));
    let enter = block_on(resolver.prepare_pre_step_decision(
        &target,
        PreStepDecision::Enter {
            messages: vec![direct],
            starts_request_series: true,
        },
        "seed",
        "seed",
        None,
    ))
    .unwrap();
    let PreStepDecision::Enter {
        messages,
        starts_request_series,
    } = enter
    else {
        panic!("expected enter decision");
    };
    assert!(starts_request_series);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1].source["kind"], json!("session-reference"));

    let malformed_enter = block_on(resolver.prepare_pre_step_decision(
        &target,
        PreStepDecision::Enter {
            messages: vec![malformed],
            starts_request_series: true,
        },
        "seed",
        "seed",
        None,
    ));
    assert!(malformed_enter.is_err());
}

#[test]
fn direct_messages_replace_mentions_and_place_context_after_citing_message() {
    let surface = snapshot(
        "source",
        vec![user_event(0, "fact", json!({"kind":"user"}))],
    );
    let dependencies = resolver_dependencies(
        Vec::new(),
        [("source".to_owned(), surface)].into_iter().collect(),
        None,
    );
    let resolver = SessionReferenceResolver::new(Config::default(), dependencies).unwrap();
    let target = ReferenceTargetAgent::from_header(&header("target", None, 1));
    let mention = format_session_reference_mention(&SessionReferenceInput {
        session_id: id("source"),
        label: Some("Research".to_owned()),
    });
    let direct = UserMessage::new(
        vec![
            ContentBlock::text(format!("compare {mention} now")),
            ContentBlock {
                kind: "reasoning".to_owned(),
                text: Some("preserve".to_owned()),
                extra: Default::default(),
            },
        ],
        json!({"kind":"user"}),
    );
    let plugin = UserMessage::new(vec![ContentBlock::text("plugin")], json!({"kind":"test"}));
    let messages = block_on(resolver.prepare_direct_messages(
        &target,
        vec![direct, plugin],
        "seed",
        "seed",
        None,
    ))
    .unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(
        messages[0].content[0].text.as_deref(),
        Some("compare @Research now")
    );
    assert_eq!(messages[0].content[1].kind, "reasoning");
    assert_eq!(messages[1].source["kind"], json!("session-reference"));
    assert_eq!(messages[2].content[0].text.as_deref(), Some("plugin"));
}
