//! Request-header reconstruction utilities over full `request/header` events.
//!
//! Mirrors `packages/core/session/src/request-header.ts`: canonical snapshots
//! omit empty tools and ineffective adapter defaults, and equality is
//! field-wise over the exact conversation call configuration. Raw event rows
//! are interpreted into the precise [`EpochHeader`] contract at this boundary;
//! malformed rows fail loudly instead of being folded as opaque JSON.

use dsh_core::events::EventEnvelope;
use dsh_llm_llm::units::u085b::call_config_equals;

use crate::units::u023b::types::{EpochHeader, RequestHeaderData, canonical_json_string};

/// Normalize a header to canonical form. The input is not mutated.
pub fn canonical_header(header: &EpochHeader) -> EpochHeader {
    let mut canonical = header.clone();
    if !canonical
        .adapter_defaults
        .is_some_and(|defaults| defaults.is_effective())
    {
        canonical.adapter_defaults = None;
    }
    if canonical.tools.as_ref().is_some_and(Vec::is_empty) {
        canonical.tools = None;
    }
    canonical
}

/// Field-wise equality over canonical headers. Tool schemas compare in order
/// with the same JavaScript `JSON.stringify` numeric semantics used by the oracle.
pub fn header_equals(a: &EpochHeader, b: &EpochHeader) -> bool {
    if !call_config_equals(&a.config, &b.config) || a.adapter_defaults != b.adapter_defaults {
        return false;
    }
    let empty = Vec::new();
    let at = a.tools.as_ref().unwrap_or(&empty);
    let bt = b.tools.as_ref().unwrap_or(&empty);
    at.len() == bt.len()
        && at.iter().zip(bt.iter()).all(|(left, right)| {
            canonical_json_string(
                &dsh_prelude::serde_json::to_value(left).expect("ToolSchema is JSON-serializable"),
            ) == canonical_json_string(
                &dsh_prelude::serde_json::to_value(right).expect("ToolSchema is JSON-serializable"),
            )
        })
}

/// Fold header events of a log into the latest canonical header.
///
/// This raw-log path validates the precise payload shape while decoding. A
/// malformed durable row is a contract violation and is reported rather than
/// silently skipped; valid non-header events are ignored as in the oracle.
pub fn fold_request_header(
    events: &[EventEnvelope],
    from: Option<EpochHeader>,
) -> Result<Option<EpochHeader>, String> {
    let mut state = from;
    for event in events {
        if event.kind != "request/header" {
            continue;
        }
        let payload: RequestHeaderData = dsh_prelude::serde_json::from_value(event.data.clone())
            .map_err(|error| {
                format!(
                    "invalid request/header payload at seq {}: {error}",
                    event.seq.get()
                )
            })?;
        state = Some(canonical_header(&payload.header));
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use dsh_llm_llm::units::u085b::{LlmCallConfig, ToolSchema};
    use dsh_prelude::serde_json::json;

    fn config() -> LlmCallConfig {
        LlmCallConfig {
            provider: "deepseek".into(),
            model: "chat".into(),
            reasoning_effort: None,
            temperature: None,
            max_tokens: None,
            stop: Some(vec!["END".into()]),
        }
    }

    #[test]
    fn canonicalizes_and_folds_precise_headers() {
        let header = EpochHeader {
            config: config(),
            adapter_defaults: Some(crate::units::u023b::types::LlmCallConfigAdapterDefaults {
                reasoning_effort: None,
                max_tokens: None,
            }),
            tools: Some(Vec::new()),
        };
        let canonical = canonical_header(&header);
        assert_eq!(canonical.adapter_defaults, None);
        assert_eq!(canonical.tools, None);
        assert!(header_equals(&canonical, &canonical_header(&header)));

        let events = vec![EventEnvelope {
            kind: "request/header".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 0,
            data: json!({
                "header": {
                    "config": { "provider": "deepseek", "model": "chat", "stop": ["END"] },
                    "adapterDefaults": { "maxTokens": true },
                    "tools": []
                },
                "reason": "initial"
            }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }];
        let folded = fold_request_header(&events, None).unwrap().unwrap();
        assert_eq!(folded.config.provider, "deepseek");
        assert_eq!(
            folded.adapter_defaults.unwrap().max_tokens,
            Some(crate::units::u023b::types::JsonTrue)
        );
        assert_eq!(folded.tools, None);
    }

    #[test]
    fn tool_schema_equality_uses_javascript_numeric_semantics() {
        let mut header = EpochHeader {
            config: config(),
            adapter_defaults: None,
            tools: Some(vec![ToolSchema {
                defer_loading: None,
                name: "read".into(),
                description: "Read".into(),
                parameters: dsh_prelude::serde_json::Map::from_iter([("x".into(), json!(1))]),
            }]),
        };
        let same = canonical_header(&header);
        header.tools.as_mut().unwrap()[0]
            .parameters
            .insert("x".into(), json!(1.0));
        assert!(header_equals(&same, &canonical_header(&header)));
    }

    #[test]
    fn malformed_header_rows_fail_loudly() {
        let events = vec![EventEnvelope {
            kind: "request/header".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 0,
            data: json!({ "header": { "config": {} }, "reason": "initial" }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }];
        assert!(
            fold_request_header(&events, None)
                .unwrap_err()
                .contains("invalid request/header payload")
        );
    }
}
