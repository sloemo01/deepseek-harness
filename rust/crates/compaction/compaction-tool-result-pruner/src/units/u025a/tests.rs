//! Behavior tests ported from `tests/tool-result-pruner.spec.ts` in the oracle.

use serde_json::json;

use dsh_llm_llm::units::u085a::{ContentBlock, Message, MessageSource};

use super::config::{
    DEFAULTS, PRUNE_MARKER, code_point_length, resolve_config, resolve_config_json,
};
use super::facade::{ShadowPriceData, ToolResultPruneSession, ToolResultSurfaceEvent};
use super::pruner::ToolResultPruner;
use super::types::ToolResultPruneConfig;

const SMALL: ToolResultPruneConfig = ToolResultPruneConfig {
    threshold_chars: Some(50.0),
    head_chars: Some(4.0),
    tail_chars: Some(3.0),
};

fn service(config: ToolResultPruneConfig) -> ToolResultPruner {
    ToolResultPruner::new(config).expect("test configuration resolves")
}

fn small() -> ToolResultPruner {
    service(SMALL)
}

fn tool_message(call_id: &str, content: Vec<ContentBlock>, is_error: Option<bool>) -> Message {
    Message::Tool {
        id: format!("msg-{call_id}"),
        content,
        source: MessageSource::Tool {
            call_id: call_id.to_owned(),
        },
        tool_call_id: call_id.to_owned(),
        is_error,
    }
}

/// In-memory session mirror implementing the integration facade with the real
/// surface-replace semantics: a replacement shadows its original node.
struct MockSession {
    next_seq: u64,
    surface: Vec<u64>,
    /// `(seq, type, data)` in log order.
    events: Vec<(u64, &'static str, serde_json::Value)>,
    shadow_prices: Vec<(u64, ShadowPriceData)>,
}

impl MockSession {
    fn new() -> Self {
        Self {
            next_seq: 0,
            surface: Vec::new(),
            events: Vec::new(),
            shadow_prices: Vec::new(),
        }
    }

    fn append_tool_result(
        &mut self,
        call_id: &str,
        content: Vec<ContentBlock>,
        extra: serde_json::Value,
    ) -> u64 {
        let message = tool_message(
            call_id,
            content,
            extra.get("isError").and_then(|v| v.as_bool()),
        );
        let mut data = json!({
            "turn": 1,
            "step": 1,
            "message": serde_json::to_value(&message).unwrap(),
        });
        if let serde_json::Value::Object(extra) = extra {
            for (key, value) in extra {
                data[key] = value;
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        self.events.push((seq, "tool/result", data));
        self.surface.push(seq);
        seq
    }

    fn event_data(&self, seq: u64) -> &serde_json::Value {
        &self
            .events
            .iter()
            .find(|(event_seq, ..)| *event_seq == seq)
            .unwrap()
            .2
    }
}

impl ToolResultPruneSession for MockSession {
    fn surface_nodes(&self) -> Vec<u64> {
        self.surface.clone()
    }

    fn tool_result_event_at(&self, seq: u64) -> Option<ToolResultSurfaceEvent> {
        let (_, kind, data) = self
            .events
            .iter()
            .find(|(event_seq, ..)| *event_seq == seq)?;
        if *kind != "tool/result" {
            return None;
        }
        let message: Message = serde_json::from_value(data["message"].clone()).unwrap();
        Some(ToolResultSurfaceEvent {
            seq,
            data: data.clone(),
            message,
        })
    }

    fn append_shadow_price(&mut self, data: ShadowPriceData) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.events.push((
            seq,
            "compaction/prune",
            serde_json::to_value(&data).unwrap(),
        ));
        self.shadow_prices.push((seq, data));
        seq
    }

    fn append_tool_result_replacement(
        &mut self,
        original_seq: u64,
        data: serde_json::Value,
    ) -> Result<u64, String> {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.events.push((seq, "tool/result", data));
        // surfaceOp: { op: 'replace', startSeq, endSeq } shadows the original node.
        let index = self
            .surface
            .iter()
            .position(|node| *node == original_seq)
            .unwrap();
        self.surface[index] = seq;
        Ok(seq)
    }
}

/// Pricing oracle mirroring a token-meter-style estimator for expectations.
fn estimate(message: &Message) -> u64 {
    message
        .content()
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => (text.len() as u64).div_ceil(4),
            _ => 0,
        })
        .sum()
}

#[test]
fn resolves_detached_defaults_and_partial_overrides() {
    let resolved = resolve_config(ToolResultPruneConfig {
        threshold_chars: Some(100.0),
        head_chars: Some(20.0),
        tail_chars: Some(10.0),
    })
    .unwrap();
    assert_eq!(
        resolved,
        super::types::ResolvedConfig {
            threshold_chars: 100,
            head_chars: 20,
            tail_chars: 10,
        }
    );
    assert_eq!(DEFAULTS.threshold_chars, 8192);
    assert_eq!(DEFAULTS.head_chars, 4096);
    assert_eq!(DEFAULTS.tail_chars, 1024);
    assert_eq!(
        resolve_config(ToolResultPruneConfig::default()).unwrap(),
        DEFAULTS
    );
}

#[test]
fn rejects_stale_keys_invalid_scalars_and_an_output_budget_above_threshold() {
    let err = resolve_config(ToolResultPruneConfig {
        threshold_chars: Some(0.0),
        ..Default::default()
    })
    .unwrap_err();
    assert!(
        err.contains("thresholdChars (0) must be a positive integer"),
        "unexpected error: {err}"
    );
    let err = resolve_config(ToolResultPruneConfig {
        head_chars: Some(-1.0),
        ..Default::default()
    })
    .unwrap_err();
    assert!(
        err.contains("headChars (-1) must be a non-negative integer"),
        "unexpected error: {err}"
    );
    let err = resolve_config(ToolResultPruneConfig {
        tail_chars: Some(1.5),
        ..Default::default()
    })
    .unwrap_err();
    assert!(
        err.contains("tailChars (1.5) must be a non-negative integer"),
        "unexpected error: {err}"
    );
    let err = resolve_config(ToolResultPruneConfig {
        threshold_chars: Some(50.0),
        head_chars: Some(20.0),
        tail_chars: Some(20.0),
    })
    .unwrap_err();
    assert!(
        err.contains("headChars + marker + tailChars"),
        "unexpected error: {err}"
    );
    let err = resolve_config_json(&json!({ "threshold": 10 })).unwrap_err();
    assert!(
        err.contains("unknown key \"threshold\" (allowed: thresholdChars, headChars, tailChars)"),
        "unexpected error: {err}"
    );
}

#[test]
fn measures_text_code_points_only_and_skips_content_within_threshold() {
    let prune = small();
    let blocks = vec![
        ContentBlock::Text {
            text: "a\u{1F600}b".to_owned(),
        },
        ContentBlock::Reasoning {
            text: "not measured".to_owned(),
        },
    ];
    assert_eq!(prune.measure_content(&blocks), 3);
    assert_eq!(prune.prune_content(&blocks).unwrap(), None);
    assert_eq!(code_point_length("a\u{1F600}b"), 3);
}

#[test]
fn keeps_configured_head_and_tail_without_splitting_surrogate_pairs() {
    let prune = small();
    let result = prune
        .prune_content(&[ContentBlock::Text {
            text: "\u{1F600}".repeat(60),
        }])
        .unwrap()
        .unwrap();
    assert_eq!(
        result,
        vec![ContentBlock::Text {
            text: format!(
                "{}{PRUNE_MARKER}{}",
                "\u{1F600}".repeat(4),
                "\u{1F600}".repeat(3)
            ),
        }]
    );
    assert!(prune.measure_content(&result) <= 50);
}

#[test]
fn preserves_non_text_blocks_and_their_relative_ordering_across_removed_text() {
    let prune = small();
    let reasoning = ContentBlock::Reasoning {
        text: "private-rich-block".to_owned(),
    };
    let call = ContentBlock::ToolCall {
        id: "nested".to_owned(),
        name: "nested".to_owned(),
        arguments: "{}".to_owned(),
    };
    let result = prune
        .prune_content(&[
            ContentBlock::Text {
                text: "A".repeat(40),
            },
            reasoning.clone(),
            ContentBlock::Text {
                text: "B".repeat(30),
            },
            call.clone(),
            ContentBlock::Text {
                text: "C".repeat(30),
            },
        ])
        .unwrap()
        .unwrap();
    assert_eq!(
        result,
        vec![
            ContentBlock::Text {
                text: format!("AAAA{PRUNE_MARKER}"),
            },
            reasoning,
            call,
            ContentBlock::Text {
                text: "CCC".to_owned(),
            },
        ]
    );
    assert!(prune.measure_content(&result) <= 50);
}

#[test]
fn supports_zero_sized_head_and_tail_while_still_shrinking() {
    let prune = service(ToolResultPruneConfig {
        threshold_chars: Some(code_point_length(PRUNE_MARKER) as f64),
        head_chars: Some(0.0),
        tail_chars: Some(0.0),
    });
    let result = prune
        .prune_content(&[ContentBlock::Text {
            text: "x".repeat(100),
        }])
        .unwrap()
        .unwrap();
    assert_eq!(
        result,
        vec![ContentBlock::Text {
            text: PRUNE_MARKER.to_owned(),
        }]
    );
    assert_eq!(
        prune.measure_content(&result) as u64,
        prune.config.threshold_chars
    );
}

#[test]
fn prune_marker_matches_oracle_bytes() {
    assert_eq!(PRUNE_MARKER, "\n\n[... tool result middle pruned ...]\n\n");
    assert_eq!(code_point_length(PRUNE_MARKER), 39);
}

#[test]
fn prunes_a_stable_snapshot_preserves_all_data_and_cites_the_replaced_result() {
    let mut session = MockSession::new();
    let original_seq = session.append_tool_result(
        "one",
        vec![ContentBlock::Text {
            text: "x".repeat(100),
        }],
        json!({
            "isError": true,
            "error": { "name": "ExitError", "code": "EXIT_1" },
            "meta": { "diff": ["a", "b"] },
            "futureField": { "nested": true },
        }),
    );

    let result = small().prune_session(&mut session, estimate).unwrap();
    assert_eq!(result.pruned.len(), 1);
    assert!(result.chars_removed > 0);
    let entry = &result.pruned[0];
    assert_eq!(entry.original_seq, original_seq);
    assert_eq!(entry.call_id, "one");
    assert_eq!(entry.chars_before, 100);
    assert!(entry.chars_after <= 50);

    // The original event data is untouched in the log.
    let original = session.event_data(original_seq);
    assert_eq!(
        original["message"]["content"][0]["text"],
        serde_json::Value::String("x".repeat(100))
    );

    // The replacement preserves every data field except the pruned content.
    let replacement = session.event_data(entry.replacement_seq);
    assert_eq!(replacement["turn"], json!(1));
    assert_eq!(replacement["step"], json!(1));
    assert_eq!(replacement["isError"], json!(true));
    assert_eq!(
        replacement["error"],
        json!({ "name": "ExitError", "code": "EXIT_1" })
    );
    assert_eq!(replacement["meta"], json!({ "diff": ["a", "b"] }));
    assert_eq!(replacement["futureField"], json!({ "nested": true }));
    assert_eq!(replacement["message"]["role"], json!("tool"));
    assert_eq!(replacement["message"]["toolCallId"], json!("one"));
    assert_eq!(replacement["message"]["source"]["callId"], json!("one"));
    assert_eq!(replacement["message"]["isError"], json!(true));
    let text = replacement["message"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        text.contains(PRUNE_MARKER),
        "replacement must carry the marker"
    );
    assert!(text.starts_with("xxxx"), "head retained: {text}");
    assert!(text.ends_with("xxx"), "tail retained: {text}");

    // The surface shadows the original node.
    assert!(!session.surface.contains(&original_seq));
    assert!(session.surface.contains(&entry.replacement_seq));

    // Shadow-price protocol: the metering event sits directly before the
    // replacement and prices the shadowed node with the shared estimator.
    let shadow_price = &session.events[entry.replacement_seq as usize - 1];
    assert_eq!(shadow_price.1, "compaction/prune");
    assert_eq!(
        shadow_price.2["shadowedRange"],
        json!({ "start": original_seq, "end": original_seq })
    );
    assert_eq!(shadow_price.2["shadowedSeqs"], json!([original_seq]));
    let original_message = tool_message(
        "one",
        vec![ContentBlock::Text {
            text: "x".repeat(100),
        }],
        Some(true),
    );
    assert_eq!(
        shadow_price.2["shadowedTokenCount"],
        json!(estimate(&original_message))
    );
}

#[test]
fn prunes_multiple_results_skips_short_ones_and_converges_in_one_pass() {
    let mut session = MockSession::new();
    session.append_tool_result(
        "a",
        vec![ContentBlock::Text {
            text: "A".repeat(100),
        }],
        json!({}),
    );
    session.append_tool_result(
        "b",
        vec![ContentBlock::Text {
            text: "short".to_owned(),
        }],
        json!({}),
    );
    session.append_tool_result(
        "c",
        vec![ContentBlock::Text {
            text: "C".repeat(80),
        }],
        json!({}),
    );

    let prune = small();
    let first = prune.prune_session(&mut session, estimate).unwrap();
    let second = prune.prune_session(&mut session, estimate).unwrap();
    let call_ids: Vec<&str> = first
        .pruned
        .iter()
        .map(|entry| entry.call_id.as_str())
        .collect();
    assert_eq!(call_ids, vec!["a", "c"]);
    assert_eq!(
        first.chars_removed,
        first
            .pruned
            .iter()
            .map(|entry| entry.chars_before - entry.chars_after)
            .sum::<u64>()
    );
    assert!(second.pruned.is_empty());
    assert_eq!(second.chars_removed, 0);
}

#[test]
fn shadow_price_data_serializes_with_exact_wire_names() {
    let data = ShadowPriceData {
        shadowed_range: super::facade::ShadowedRange { start: 3, end: 3 },
        shadowed_seqs: vec![3],
        shadowed_token_count: 42,
    };
    assert_eq!(
        serde_json::to_value(&data).unwrap(),
        json!({
            "shadowedRange": { "start": 3, "end": 3 },
            "shadowedSeqs": [3],
            "shadowedTokenCount": 42,
        })
    );
}
