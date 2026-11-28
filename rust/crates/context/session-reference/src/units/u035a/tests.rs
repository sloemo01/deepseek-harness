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
