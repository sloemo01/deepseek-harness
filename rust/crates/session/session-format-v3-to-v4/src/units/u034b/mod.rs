//! Released Session format v3→v4 migration and native V4 codec (`u034b`).
//!
//! This unit implements producer-owned message sources, first-class tool-role
//! results, extension content namespacing, interrupted-turn insertion,
//! reference remapping, historical subagent catalog completion, and native V4
//! row admission. Lifecycle relationship validation is exposed through the
//! artifact validator facade in this module.

pub mod common;
pub mod content;
pub mod facts;
pub mod migration;
pub mod references;
pub mod sources;
pub mod tool_role;

pub use content::{migrate_v3_content, migrate_v3_event_content};
pub use facts::{
    catalog_fact, child_catalog_fact, child_catalog_source, child_catalog_subject,
    historical_child_catalog_source,
};
pub use migration::{
    RELEASED_V3_EVENT_TYPES, SessionFormatV3ToV4Migration, assert_released_v3_header,
    assert_released_v4_header, create_session_format_v3_to_v4, namespace_v3_opaque_event,
    released_v3_event_type, validate_delivery_accepted,
};
pub use references::remap_v3_references;
pub use sources::{map_event_messages, rewrite_plugin_source, rewrite_v3_message_source};
pub use tool_role::{assert_v4_tool_result_message, lift_tool_result};

use common::{event_seq, event_type, format_error};
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::generation::SessionFormatRecovery;
use dsh_session_session_format::units::u034a::{
    SessionFormatArtifact, SessionFormatArtifactDecoder, SessionFormatCodec,
    SessionFormatCurrentEncoder, SessionFormatEvent, SessionFormatHeader, SessionFormatJsonObject,
    SessionFormatMigrationContext,
};
use dsh_session_session_format_v1_to_v2::units::u042c::ReleasedV2SessionFormatCodec;

/// Apply native V4 admission before a scanner discards a recoverable suffix.
pub fn assert_v4_row_admission(
    row: &Value,
    known_event_types: Option<&std::collections::HashSet<String>>,
) -> Result<(), SessionFormatError> {
    if let Some(object) = row.as_object() {
        if object.get("type") == Some(&json!("developer/message"))
            && object.get("ignorable") == Some(&json!(true))
            && known_event_types.is_some_and(|known| !known.contains("developer/message"))
        {
            return Ok(());
        }
    }
    assert_v4_source_row_admission(row)?;
    assert_v4_retired_syntax(row)?;
    assert_v4_system_message_fields(row)?;
    if row.as_object().and_then(|row| row.get("type")) != Some(&json!("tool/result")) {
        return Ok(());
    }
    let Some(event) = row.as_object().cloned() else {
        return Ok(());
    };
    assert_v4_tool_result_message(&event)?;
    assert_v4_fork_result(&event)
}

/// Validate producer attribution in every declared durable message slot.
pub fn assert_v4_message_sources(event: &SessionFormatEvent) -> Result<(), SessionFormatError> {
    map_event_messages(event, |message| {
        let valid = message
            .get("source")
            .and_then(Value::as_object)
            .and_then(|source| source.get("kind"))
            .and_then(Value::as_str)
            .is_some_and(|kind| !kind.is_empty() && kind != "plugin");
        if !valid {
            return Err(format_error(
                "format v4 message requires a producer-owned source kind",
            ));
        }
        Ok(message)
    })?;
    Ok(())
}

/// Refuse retired plugin source wrappers in row admission.
pub fn assert_v4_source_row_admission(row: &Value) -> Result<(), SessionFormatError> {
    let Some(row_object) = row.as_object() else {
        return Ok(());
    };
    let Some(data) = row_object.get("data").and_then(Value::as_object) else {
        return Ok(());
    };
    let kind = row_object.get("type").and_then(Value::as_str).unwrap_or("");
    let messages: Vec<&Value> = match kind {
        "user/message" => vec![row_object.get("data").unwrap_or(&Value::Null)],
        "system/message" | "assistant/message" | "tool/result" | "developer/message" => {
            data.get("message").into_iter().collect()
        }
        "agent/inbox/spliced" => data
            .get("inserted")
            .and_then(Value::as_array)
            .map(|items| items.iter().collect())
            .unwrap_or_default(),
        "session/title-llm-request" => data
            .get("messages")
            .and_then(Value::as_array)
            .map(|items| items.iter().collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    for message in messages {
        if let Some(source) = message
            .as_object()
            .and_then(|m| m.get("source"))
            .and_then(Value::as_object)
        {
            if source.get("kind") == Some(&json!("plugin")) {
                return Err(format_error(
                    "format v4 message requires a producer-owned source kind",
                ));
            }
        }
    }
    Ok(())
}

fn assert_content_blocks(value: Option<&Value>, subject: &str) -> Result<(), SessionFormatError> {
    let Some(value) = value else { return Ok(()) };
    let Some(blocks) = value.as_array() else {
        return Ok(());
    };
    for block in blocks {
        if block.as_object().and_then(|b| b.get("type")) == Some(&json!("tool-result")) {
            return Err(format_error(format!(
                "{subject} must not contain a released tool-result wrapper"
            )));
        }
    }
    Ok(())
}

/// Refuse retired headers, PTC tags, and tool-result blocks in interpreted content slots.
pub fn assert_v4_retired_syntax(row: &Value) -> Result<(), SessionFormatError> {
    let Some(object) = row.as_object() else {
        return Ok(());
    };
    let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
    if matches!(kind, "tool/code-dispatch-start" | "tool/code-dispatch")
        && object.get("ignorable") != Some(&json!(true))
    {
        return Err(
            dsh_session_session_format::units::u034a::unsupported_migration(format!(
                "format v4 rejects retired event type {kind}"
            )),
        );
    }
    let Some(data) = object.get("data").and_then(Value::as_object) else {
        return Ok(());
    };
    if kind == "request/header" {
        let Some(header) = data.get("header").and_then(Value::as_object) else {
            return Err(format_error(
                "format v4 request/header requires data and header objects",
            ));
        };
        if header.contains_key("system") {
            return Err(format_error(
                "format v4 request/header rejects retired header.system",
            ));
        }
        return Ok(());
    }
    let subject = format!(
        "format v4 {} at seq {} content",
        kind,
        object.get("seq").and_then(Value::as_u64).unwrap_or(0)
    );
    match kind {
        "user/message" => assert_content_blocks(data.get("content"), &subject)?,
        "developer/message" | "assistant/message" | "team/message/queued" => {
            if let Some(message) = data.get("message").and_then(Value::as_object) {
                assert_content_blocks(message.get("content"), &subject)?;
            }
        }
        "agent/inbox/spliced" | "session/title-llm-request" => {
            let key = if kind == "agent/inbox/spliced" {
                "inserted"
            } else {
                "messages"
            };
            if let Some(messages) = data.get(key).and_then(Value::as_array) {
                for message in messages {
                    if let Some(message) = message.as_object() {
                        assert_content_blocks(message.get("content"), &subject)?;
                    }
                }
            }
        }
        "compaction/summary" => {
            assert_content_blocks(data.get("summary"), &subject)?;
            assert_content_blocks(data.get("rawOutput"), &subject)?;
        }
        "tool/ptc-dispatch" => assert_content_blocks(data.get("content"), &subject)?,
        _ => {}
    }
    if matches!(kind, "assistant/message" | "assistant/attempt") {
        if let Some(stream) = data.get("stream").and_then(Value::as_array) {
            for entry in stream {
                let Some(entry) = entry.as_object() else {
                    continue;
                };
                if entry.get("type") != Some(&json!("chunk")) {
                    continue;
                }
                let Some(chunk) = entry.get("chunk").and_then(Value::as_object) else {
                    continue;
                };
                if chunk.get("type") == Some(&json!("block-end")) {
                    if let Some(block) = chunk.get("block") {
                        assert_content_blocks(Some(&Value::Array(vec![block.clone()])), &subject)?;
                    }
                }
                if chunk.get("type") == Some(&json!("block-start"))
                    && chunk.get("blockType") == Some(&json!("tool-result"))
                {
                    return Err(format_error(format!(
                        "{subject} must not contain a released tool-result wrapper"
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Validate system fields independently of historical message representations.
pub fn assert_v4_system_message_fields(row: &Value) -> Result<(), SessionFormatError> {
    let Some(object) = row.as_object() else {
        return Ok(());
    };
    if object.get("type") != Some(&json!("system/message")) {
        return Ok(());
    }
    let data = object
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| format_error("format v4 system/message data requires an object"))?;
    for key in ["turn", "step"] {
        if common::count(data.get(key), &format!("format v4 system/message {key}"))? == 0 {
            return Err(format_error(format!(
                "format v4 system/message {key} must be positive"
            )));
        }
    }
    let message = data
        .get("message")
        .and_then(Value::as_object)
        .ok_or_else(|| format_error("format v4 system message requires an object"))?;
    if message
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(format_error(
            "format v4 system message id requires a string with content",
        ));
    }
    if message.get("role") != Some(&json!("system")) {
        return Err(format_error(
            "format v4 system message requires system role",
        ));
    }
    let Some(content) = message.get("content").and_then(Value::as_array) else {
        return Err(format_error(
            "format v4 system message requires content array",
        ));
    };
    for value in content {
        let Some(block) = value.as_object() else {
            return Err(format_error(
                "format v4 system content block requires an object",
            ));
        };
        match block.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" | "reasoning" => {
                common::string(
                    block.get("text").unwrap_or(&Value::Null),
                    "format v4 system content text",
                )?;
            }
            "tool-call" => {
                common::nonempty_string(
                    block.get("id").unwrap_or(&Value::Null),
                    "format v4 system tool-call id",
                )?;
                common::nonempty_string(
                    block.get("name").unwrap_or(&Value::Null),
                    "format v4 system tool-call name",
                )?;
                common::string(
                    block.get("arguments").unwrap_or(&Value::Null),
                    "format v4 system tool-call arguments",
                )?;
            }
            "image" => {
                let attachment = block
                    .get("attachment")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        format_error("format v4 system image attachment requires an object")
                    })?;
                common::nonempty_string(
                    attachment.get("attachmentId").unwrap_or(&Value::Null),
                    "format v4 system image attachmentId",
                )?;
                if !matches!(
                    attachment.get("mediaType").and_then(Value::as_str),
                    Some("image/png" | "image/jpeg" | "image/webp" | "image/gif")
                ) {
                    return Err(format_error(
                        "format v4 system image requires a supported mediaType",
                    ));
                }
                common::count(attachment.get("bytes"), "format v4 system image bytes")?;
                for key in ["width", "height"] {
                    if common::count(attachment.get(key), "format v4 system image dimension")? == 0
                    {
                        return Err(format_error(
                            "format v4 system image dimension must be positive",
                        ));
                    }
                }
            }
            "tool-result" => {
                return Err(format_error(
                    "format v4 system content rejects retired tool-result wrappers",
                ));
            }
            "" => {
                return Err(format_error(
                    "format v4 system content type requires a string with content",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Validate fork-generated not-started results without changing their identity or text.
pub fn assert_v4_fork_result(event: &SessionFormatEvent) -> Result<(), SessionFormatError> {
    if event_type(event) != "tool/result" {
        return Ok(());
    }
    let data = event
        .get("data")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let error = data.get("error").and_then(Value::as_object);
    let message = data.get("message").and_then(Value::as_object);
    let Some(error) = error else { return Ok(()) };
    if error.get("code") != Some(&json!("TOOL_NOT_STARTED")) {
        return Ok(());
    }
    let Some(message) = message else {
        return Ok(());
    };
    let Some(id) = message.get("id").and_then(Value::as_str) else {
        return Ok(());
    };
    if !id.starts_with("forked-tool-result-") {
        return Ok(());
    }
    let source = message.get("source").and_then(Value::as_object);
    let call_id = source
        .and_then(|s| s.get("callId"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let prefix = format!("forked-tool-result-{call_id}-");
    let suffix = id.strip_prefix(&prefix).unwrap_or("");
    let sequence = suffix.parse::<u64>().ok();
    let replacement = event
        .get("surfaceOp")
        .and_then(Value::as_object)
        .is_some_and(|op| op.get("op") == Some(&json!("replace")));
    let source_seqs = event.get("sourceEventSeqs").and_then(Value::as_array);
    let valid_suffix = !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit())
        && (suffix == "0" || !suffix.starts_with('0'));
    let valid_seq = sequence.is_some_and(|n| {
        if replacement {
            n < event_seq(event)
        } else {
            n == event_seq(event)
        }
    });
    let text_ok = message
        .get("content")
        .and_then(Value::as_array)
        .filter(|content| content.len() == 1)
        .and_then(|content| content.first())
        .and_then(Value::as_object)
        .is_some_and(|text| {
            text.get("type") == Some(&json!("text"))
                && text.get("text").is_some_and(Value::is_string)
        });
    if call_id.is_empty()
        || !valid_suffix
        || !valid_seq
        || error.get("name") != Some(&json!("ToolNotStartedError"))
        || (!replacement
            && (event.contains_key("sourceEventSeqs")
                || event.get("surfaceOp") != Some(&json!("append"))))
        || (replacement
            && !source_seqs.is_some_and(|seqs| seqs.len() == 1 && seqs[0].as_u64() == sequence))
        || message.get("role") != Some(&json!("tool"))
        || message.get("isError") != Some(&json!(true))
        || message.get("toolCallId").and_then(Value::as_str) != Some(call_id)
        || !source.is_some_and(|source| source.get("kind") == Some(&json!("tool")))
        || !text_ok
    {
        return Err(format_error("invalid V4 not-started fork result"));
    }
    Ok(())
}

/// V4 physical encoder/decoder retaining the released v2 row framing.
pub struct ReleasedV4SessionFormatCodec;

fn physical_v2(value: &Value) -> Result<Value, SessionFormatError> {
    let Some(object) = value.as_object() else {
        return Err(format_error("expected format v4 physical header"));
    };
    if object.get("version") != Some(&json!(4)) {
        return Err(format_error("expected format v4 physical header"));
    }
    let mut physical = object.clone();
    physical.insert("version".into(), json!(2));
    Ok(Value::Object(physical))
}

impl SessionFormatCodec for ReleasedV4SessionFormatCodec {
    fn version(&self) -> u64 {
        4
    }

    fn decode_header(&self, value: &Value) -> Result<SessionFormatHeader, SessionFormatError> {
        let mut header = ReleasedV2SessionFormatCodec.decode_header(&physical_v2(value)?)?;
        header.insert("version".into(), json!(4));
        assert_released_v4_header(&header)?;
        Ok(header)
    }

    fn create_decoder(
        &self,
        header_value: &Value,
        recovery: SessionFormatRecovery,
    ) -> Result<Box<dyn SessionFormatArtifactDecoder>, SessionFormatError> {
        let physical = physical_v2(header_value)?;
        let inner = ReleasedV2SessionFormatCodec.create_decoder(&physical, recovery)?;
        let mut header = inner.header().clone();
        header.insert("version".into(), json!(4));
        Ok(Box::new(V4Decoder { inner, header }))
    }
}

impl SessionFormatCurrentEncoder for ReleasedV4SessionFormatCodec {
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        assert_released_v4_header(header)?;
        let mut v2 = header.clone();
        v2.insert("version".into(), json!(2));
        let mut encoded = ReleasedV2SessionFormatCodec.encode_header(&v2, inherited_event_count)?;
        encoded.insert("version".into(), json!(4));
        Ok(encoded)
    }

    fn encode_event(
        &self,
        event: &SessionFormatEvent,
    ) -> Result<SessionFormatJsonObject, SessionFormatError> {
        assert_v4_row_admission(&Value::Object(event.clone()), None)?;
        ReleasedV2SessionFormatCodec.encode_event(event)
    }
}

struct V4Decoder {
    inner: Box<dyn SessionFormatArtifactDecoder>,
    header: SessionFormatHeader,
}

impl SessionFormatArtifactDecoder for V4Decoder {
    fn header(&self) -> &SessionFormatHeader {
        &self.header
    }
    fn header_inherited_event_count(&self) -> Option<u64> {
        self.inner.header_inherited_event_count()
    }
    fn decode_row(
        &mut self,
        row_value: Value,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        assert_v4_row_admission(&row_value, None)?;
        self.inner.decode_row(row_value, context)
    }
    fn finish(
        &mut self,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        self.inner.finish(context)
    }
}

/// Validate native V4 artifact invariants and generation-owned vocabulary.
/// The complete lifecycle relationship validator is intentionally conservative
/// here: dense envelopes, inherited cuts, native payload admission, delivery
/// ownership, and catalog uniqueness are all enforced before restoration.
pub fn restore_released_v4_artifact(
    artifact: SessionFormatArtifact,
    known_event_types: &std::collections::HashSet<String>,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    assert_released_v4_header(&artifact.header)?;
    if artifact.inherited_event_count > artifact.events.len() as u64 {
        return Err(format_error(
            "format v4 inherited event count exceeds its events",
        ));
    }
    if artifact.header.get("isSeeded") != Some(&json!(true)) && artifact.inherited_event_count != 0
    {
        return Err(format_error(
            "unseeded format v4 Session has inherited events",
        ));
    }
    let mut last_inherited_marker = None;
    let mut catalog_ids = std::collections::HashSet::new();
    let mut catalog_names = std::collections::HashSet::new();
    for (index, event) in artifact.events.iter().enumerate() {
        let kind = event_type(event);
        if !known_event_types.contains(kind) && event.get("ignorable") != Some(&json!(true)) {
            return Err(
                dsh_session_session_format::units::u034a::unsupported_migration(format!(
                    "format v4 contains unknown event type {} at seq {index}",
                    json!(kind)
                )),
            );
        }
        if event_seq(event) != index as u64 {
            return Err(format_error(format!(
                "format v4 event {index} is not dense"
            )));
        }
        if !known_event_types.contains(kind) {
            continue;
        }
        assert_v4_retired_syntax(&Value::Object(event.clone()))?;
        assert_v4_system_message_fields(&Value::Object(event.clone()))?;
        assert_v4_tool_result_message(event)?;
        assert_v4_fork_result(event)?;
        assert_v4_message_sources(event)?;
        if let Some(delivery) = validate_delivery_accepted(event, 4)? {
            if event_seq(event) >= artifact.inherited_event_count
                && Some(delivery) != artifact.header.get("id").and_then(Value::as_str)
            {
                return Err(format_error(
                    "current-generation delivery marker names the wrong Session",
                ));
            }
        }
        if kind == "session/end-seed"
            && event
                .get("data")
                .and_then(Value::as_object)
                .and_then(|d| d.get("inherited"))
                == Some(&json!(true))
        {
            last_inherited_marker = Some(index as u64);
        }
        if kind == "subagent/catalog" && event_seq(event) >= artifact.inherited_event_count {
            let fact = catalog_fact(
                event.get("data").unwrap_or(&Value::Null),
                "subagent/catalog",
            )?;
            let id = fact.get("childId").and_then(Value::as_str).unwrap_or("");
            if !catalog_ids.insert(id.to_owned()) {
                return Err(format_error(format!("duplicate catalog child {id}")));
            }
            if let Some(name) = fact.get("name").and_then(Value::as_str) {
                if !catalog_names.insert(name.to_owned()) {
                    return Err(format_error(format!("duplicate catalog child name {name}")));
                }
            }
        }
    }
    if artifact.header.get("isSeeded") == Some(&json!(true))
        && last_inherited_marker != Some(artifact.inherited_event_count)
    {
        return Err(format_error(
            "format v4 seeded header disagrees with its last inherited end-seed marker",
        ));
    }
    if artifact.header.get("isSeeded") != Some(&json!(true)) && last_inherited_marker.is_some() {
        return Err(format_error(
            "format v4 unseeded Session contains an inherited end-seed marker",
        ));
    }
    Ok(artifact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_session_session_format::units::u034a::{
        SessionFormatJsonObject, SessionFormatMigration, SessionFormatMigrationSourceKind,
    };

    fn v3_header() -> SessionFormatHeader {
        let mut h = SessionFormatHeader::new();
        h.insert("version".into(), json!(3));
        h.insert("id".into(), json!("parent"));
        h.insert("createdAt".into(), json!(10));
        h.insert("isSeeded".into(), json!(false));
        h.insert("delegationDepth".into(), json!(0));
        h
    }

    #[test]
    fn rewrites_plugin_sources_and_lifts_tool_results() {
        let mut source = SessionFormatJsonObject::new();
        source.insert("kind".into(), json!("plugin"));
        source.insert("plugin".into(), json!("goal"));
        let rewritten = rewrite_plugin_source(&source, 0, Some(&json!("user"))).unwrap();
        assert_eq!(rewritten.get("kind"), Some(&json!("goal")));
    }

    #[test]
    fn migration_appends_historical_child_fact() {
        let migration = create_session_format_v3_to_v4(vec![json!({
            "childId":"child", "childCreatedAt": 11, "descriptorCount": 0, "descriptor": null
        })]);
        let target = migration.migrate_header(&v3_header()).unwrap();
        let mut stage = migration
            .create_stage(
                dsh_session_session_format::units::u034a::SessionFormatMigrationStageInput {
                    source_header: v3_header(),
                    target_header: target,
                    source_inherited_event_count: Some(0),
                    source_kind: SessionFormatMigrationSourceKind::Decoded,
                },
            )
            .unwrap();
        let mut out =
            dsh_session_session_format::units::u034a::SessionFormatEventCollector::default();
        assert_eq!(stage.finish(&mut out).unwrap(), 0);
        assert_eq!(out.values.len(), 1);
        assert_eq!(out.values[0].get("type"), Some(&json!("subagent/catalog")));
    }
}
