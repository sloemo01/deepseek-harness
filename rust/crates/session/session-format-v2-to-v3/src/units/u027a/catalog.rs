//! Catalog-facing released-V3 codec, migration, and artifact restoration.
//!
//! Ports `codec.ts`, the trait-facing half of `migration.ts`, and
//! `validation.ts` from `packages/session/session-format-v2-to-v3`, binding
//! the streaming transformation internals of [`super`] to the shared
//! `dsh_session_session_format` catalog traits.

use std::sync::Arc;

use dsh_prelude::serde_json::{Map, Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::generation::SessionFormatRecovery;
use dsh_session_session_format::units::u034a::{
    SessionFormatArtifact, SessionFormatArtifactDecoder, SessionFormatCodec,
    SessionFormatCurrentEncoder, SessionFormatEvent, SessionFormatHeader, SessionFormatMigration,
    SessionFormatMigrationContext, SessionFormatMigrationStage, SessionFormatMigrationStageInput,
    is_session_format_json_object, snapshot_session_format_json,
};
use dsh_session_session_format_v1_to_v2::units::u042c::{
    ReleasedV2SessionFormatCodec, assert_released_v2_header, restore_released_v2_artifact,
};

use super::{
    ReleasedV2ToV3Stage, assert_v3_event, assert_v3_event_admission, assert_v3_structural_row,
    is_surface_type, migrate_header,
};

/// Bridge the streaming unit's error vocabulary into the shared catalog error.
fn bridge(error: super::SessionFormatError) -> SessionFormatError {
    match error {
        super::SessionFormatError::Format(message) => SessionFormatError::Format(message),
        super::SessionFormatError::UnsupportedMigration(message) => {
            SessionFormatError::UnsupportedMigration(message)
        }
    }
}

fn format_error(message: impl Into<String>) -> SessionFormatError {
    SessionFormatError::Format(message.into())
}

fn record<'a>(
    value: Option<&'a Value>,
    label: &str,
) -> Result<&'a Map<String, Value>, SessionFormatError> {
    value
        .and_then(Value::as_object)
        .ok_or_else(|| format_error(format!("{label} must be an object")))
}

/// Validate v3 logical metadata with the released-v2 fields.
pub fn assert_released_v3_header(header: &SessionFormatHeader) -> Result<(), SessionFormatError> {
    if header.get("version") != Some(&json!(3)) {
        return Err(format_error("expected format v3 header"));
    }
    let mut downgraded = header.clone();
    downgraded.insert("version".into(), json!(2));
    assert_released_v2_header(&downgraded)
}

/// Refuse required predecessor PTC tags without interpreting native extension payloads.
pub fn assert_v3_event_admission_catalog(event: &Value) -> Result<(), SessionFormatError> {
    assert_v3_event_admission(event).map_err(bridge)
}

/// Validate owned V3 admission rules before a scanner or codec can discard a
/// recoverable tail.
pub fn assert_v3_row_admission(row: &Value) -> Result<(), SessionFormatError> {
    assert_v3_structural_row(row).map_err(bridge)?;
    if row.is_object() {
        assert_v3_event_admission(row).map_err(bridge)?;
    }
    Ok(())
}

/// Rewrite a validated v3 physical header to its structurally identical v2 form.
fn v2_physical_header(value: &Value) -> Result<SessionFormatHeader, SessionFormatError> {
    let header = snapshot_session_format_json(value, "format v3 physical header")?;
    if !is_session_format_json_object(&header) || header.get("version") != Some(&json!(3)) {
        return Err(format_error("expected format v3 physical Session header"));
    }
    let mut rewritten = header.as_object().expect("checked object").clone();
    rewritten.insert("version".into(), json!(2));
    Ok(rewritten)
}

fn v3_header(mut header: SessionFormatHeader) -> SessionFormatHeader {
    header.insert("version".into(), json!(3));
    header
}

/// V3 codec: structural admission before recovery, canonical validation after decoding.
pub struct ReleasedV3SessionFormatCodec;

impl SessionFormatCodec for ReleasedV3SessionFormatCodec {
    fn version(&self) -> u64 {
        3
    }

    fn decode_header(&self, value: &Value) -> Result<SessionFormatHeader, SessionFormatError> {
        let inner = ReleasedV2SessionFormatCodec
            .decode_header(&Value::Object(v2_physical_header(value)?))?;
        Ok(v3_header(inner))
    }

    fn create_decoder(
        &self,
        header_value: &Value,
        recovery: SessionFormatRecovery,
    ) -> Result<Box<dyn SessionFormatArtifactDecoder>, SessionFormatError> {
        let inner = ReleasedV2SessionFormatCodec
            .create_decoder(&Value::Object(v2_physical_header(header_value)?), recovery)?;
        let header = v3_header(inner.header().clone());
        Ok(Box::new(ReleasedV3Decoder {
            inner,
            header,
            recovery,
            issue: None,
            accepted_inherited_cut: None,
        }))
    }
}

impl SessionFormatCurrentEncoder for ReleasedV3SessionFormatCodec {
    fn encode_header(
        &self,
        header: &SessionFormatHeader,
        inherited_event_count: u64,
    ) -> Result<dsh_session_session_format::units::u034a::SessionFormatJsonObject, SessionFormatError>
    {
        assert_released_v3_header(header)?;
        let mut downgraded = header.clone();
        downgraded.insert("version".into(), json!(2));
        let mut encoded =
            ReleasedV2SessionFormatCodec.encode_header(&downgraded, inherited_event_count)?;
        encoded.insert("version".into(), json!(3));
        Ok(encoded)
    }

    fn encode_event(
        &self,
        event: &SessionFormatEvent,
    ) -> Result<dsh_session_session_format::units::u034a::SessionFormatJsonObject, SessionFormatError>
    {
        let value = Value::Object(event.clone());
        assert_v3_event_admission(&value).map_err(bridge)?;
        assert_v3_event(&value).map_err(bridge)?;
        ReleasedV2SessionFormatCodec.encode_event(event)
    }
}

/// Interposing decoder context applying canonical v3 admission to decoded events.
///
/// The shared context trait cannot return errors, so admission failures are
/// recorded and surface from the owning `decode_row`/`finish` exactly where
/// the oracle's synchronous throw interrupts decoding.
struct V3Interception<'a> {
    outer: &'a mut dyn SessionFormatMigrationContext,
    recovery: SessionFormatRecovery,
    issue: &'a mut Option<SessionFormatError>,
    accepted_inherited_cut: &'a mut Option<u64>,
    emission_error: Option<SessionFormatError>,
}

impl V3Interception<'_> {
    fn fail(&mut self, error: SessionFormatError) {
        if self.emission_error.is_none() {
            self.emission_error = Some(error);
        }
    }
}

impl SessionFormatMigrationContext for V3Interception<'_> {
    fn emit_event(&mut self, event: SessionFormatEvent) {
        // Once the oracle's throw points are reached, no further rows are processed.
        if self.emission_error.is_some() {
            return;
        }
        let value = Value::Object(event.clone());
        if let Err(error) = assert_v3_event_admission(&value).map_err(bridge) {
            self.fail(error);
            return;
        }
        if self.issue.is_none()
            && let Err(invalid) = assert_v3_event(&value).map_err(bridge)
        {
            if self.recovery == SessionFormatRecovery::Strict {
                self.fail(invalid);
                return;
            }
            *self.issue = Some(invalid);
        }
        if self.issue.is_some() {
            if event.get("type").and_then(Value::as_str) == Some("turn/end") {
                let issue = self.issue.take().expect("checked");
                self.fail(issue);
            }
            return;
        }
        if event.get("type").and_then(Value::as_str) == Some("session/end-seed")
            && event
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("inherited"))
                == Some(&json!(true))
        {
            let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
            *self.accepted_inherited_cut = Some(seq);
        }
        self.outer.emit_event(event);
    }

    fn emit_run(
        &mut self,
        run: Box<dyn dsh_session_session_format::units::u034a::SessionFormatEventRun>,
    ) {
        if self.emission_error.is_some() {
            return;
        }
        self.outer.emit_run(run);
    }
}

struct ReleasedV3Decoder {
    inner: Box<dyn SessionFormatArtifactDecoder>,
    header: SessionFormatHeader,
    recovery: SessionFormatRecovery,
    issue: Option<SessionFormatError>,
    accepted_inherited_cut: Option<u64>,
}

impl SessionFormatArtifactDecoder for ReleasedV3Decoder {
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
        assert_v3_row_admission(&row_value)?;
        let mut interception = V3Interception {
            outer: context,
            recovery: self.recovery,
            issue: &mut self.issue,
            accepted_inherited_cut: &mut self.accepted_inherited_cut,
            emission_error: None,
        };
        self.inner.decode_row(row_value, &mut interception)?;
        if let Some(error) = interception.emission_error {
            return Err(error);
        }
        Ok(())
    }

    fn finish(
        &mut self,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        if self.issue.is_none() {
            return self.inner.finish(context);
        }
        let seeded = self.header.get("isSeeded") == Some(&json!(true));
        if seeded && self.accepted_inherited_cut.is_none() {
            return Err(format_error(
                "format v3 seeded Session lacks an accepted inherited end-seed marker",
            ));
        }
        if !seeded && self.accepted_inherited_cut.is_some() {
            return Err(format_error(
                "format v3 unseeded Session contains an inherited end-seed marker",
            ));
        }
        Ok(self.accepted_inherited_cut.unwrap_or(0))
    }
}

/// Streaming system-prompt promotion followed by canonical V3 envelope conversion.
pub struct SessionFormatV2ToV3Migration;

impl SessionFormatMigration for SessionFormatV2ToV3Migration {
    fn name(&self) -> &str {
        "@deepseek-ai/dsh-session-format-v2-to-v3"
    }

    fn from_version(&self) -> u64 {
        2
    }

    fn to_version(&self) -> u64 {
        3
    }

    fn migrate_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError> {
        assert_released_v2_header(header)?;
        let migrated = migrate_header(&Value::Object(header.clone())).map_err(bridge)?;
        Ok(migrated.as_object().expect("object header").clone())
    }

    fn create_stage(
        &self,
        input: SessionFormatMigrationStageInput,
    ) -> Result<Box<dyn SessionFormatMigrationStage>, SessionFormatError> {
        assert_released_v2_header(&input.source_header)?;
        let header_inherited = if input.source_header.get("isSeeded") == Some(&json!(true)) {
            None
        } else {
            Some(0)
        };
        let inner = ReleasedV2ToV3Stage::new(
            Value::Object(input.source_header.clone()),
            input.source_inherited_event_count.map(|count| count as u32),
        )
        .map_err(bridge)?;
        Ok(Box::new(V2ToV3StageAdapter {
            inner,
            header_inherited,
        }))
    }

    fn validate_target_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<(), SessionFormatError> {
        assert_released_v3_header(header)
    }
}

struct V2ToV3StageAdapter {
    inner: ReleasedV2ToV3Stage,
    header_inherited: Option<u64>,
}

impl SessionFormatMigrationStage for V2ToV3StageAdapter {
    fn header_inherited_event_count(&self) -> Option<u64> {
        self.header_inherited
    }

    fn transform_event(
        &mut self,
        event: SessionFormatEvent,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        let emitted = self
            .inner
            .transform_event(&Value::Object(event))
            .map_err(bridge)?;
        for value in emitted {
            let object = value
                .as_object()
                .expect("migration emits object events")
                .clone();
            context.emit_event(object);
        }
        Ok(())
    }

    fn finish(
        &mut self,
        _context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        self.inner.finish().map(u64::from).map_err(bridge)
    }
}

/// Recognize stable generated repair IDs without interpreting their historical suffix.
fn is_repair_identity(id: Option<&Value>, call_id: Option<&Value>) -> bool {
    let Some(call_id) = call_id.and_then(Value::as_str) else {
        return false;
    };
    let prefix = format!("interrupted-tool-result-{call_id}-");
    let Some(id) = id.and_then(Value::as_str) else {
        return false;
    };
    let Some(suffix) = id.strip_prefix(&prefix) else {
        return false;
    };
    !suffix.is_empty()
        && suffix.chars().all(|c| c.is_ascii_digit())
        && (suffix == "0" || !suffix.starts_with('0'))
        && suffix.parse::<u64>().is_ok()
}

/// Private frozen relationship view; never escapes the validator.
fn relationship_event(event: &SessionFormatEvent) -> SessionFormatEvent {
    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "tool/ptc-dispatch-start" => {
            let mut projected = event.clone();
            projected.insert("type".into(), json!("tool/code-dispatch-start"));
            projected
        }
        "tool/ptc-dispatch" => {
            let mut projected = event.clone();
            projected.insert("type".into(), json!("tool/code-dispatch"));
            projected
        }
        "tool/code-dispatch-start" | "tool/code-dispatch" => {
            let mut projected = event.clone();
            projected.insert("type".into(), json!("v3/opaque-released-event"));
            projected
        }
        "system/message" => {
            let data = event.get("data").and_then(Value::as_object);
            let message = data
                .and_then(|data| data.get("message"))
                .and_then(Value::as_object);
            if let Some(message) = message {
                let mut user_message = message.clone();
                user_message.insert("role".into(), json!("user"));
                let mut projected = event.clone();
                projected.insert("type".into(), json!("user/message"));
                projected.insert("data".into(), Value::Object(user_message));
                projected
            } else {
                event.clone()
            }
        }
        "tool/result" => {
            let Some(data) = event.get("data").and_then(Value::as_object) else {
                return event.clone();
            };
            let Some(error) = data.get("error").and_then(Value::as_object) else {
                return event.clone();
            };
            if error.get("code").and_then(Value::as_str) != Some("TOOL_NOT_STARTED") {
                return event.clone();
            }
            let Some(message) = data.get("message").and_then(Value::as_object) else {
                return event.clone();
            };
            let source = message.get("source").and_then(Value::as_object);
            let call_id = source.and_then(|source| source.get("callId"));
            let id = message.get("id");
            if !is_repair_identity(id, call_id) {
                return event.clone();
            }
            let call_id = call_id.and_then(Value::as_str).expect("checked");
            let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
            let mut repaired = message.clone();
            repaired.insert(
                "id".into(),
                json!(format!("interrupted-tool-result-{call_id}-{seq}")),
            );
            let mut projected_data = data.clone();
            projected_data.insert("message".into(), Value::Object(repaired));
            let mut projected = event.clone();
            projected.insert("data".into(), Value::Object(projected_data));
            projected
        }
        _ => event.clone(),
    }
}

/// Validate system ownership, protected-head operations, ordinary relationships,
/// and inherited cut. Returns the same validated artifact.
pub fn restore_released_v3_artifact(
    artifact: SessionFormatArtifact,
    known_event_types: &std::collections::HashSet<String>,
) -> Result<SessionFormatArtifact, SessionFormatError> {
    assert_released_v3_header(&artifact.header)?;
    let mut step: Option<(Value, Value)> = None;
    let mut head: Option<u64> = None;
    let mut has_surface = false;
    let mut events = Vec::with_capacity(artifact.events.len());
    for event in &artifact.events {
        let value = Value::Object(event.clone());
        assert_v3_event_admission(&value).map_err(bridge)?;
        assert_v3_event(&value).map_err(bridge)?;
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        let system = kind == "system/message";
        let seq = event.get("seq").and_then(Value::as_u64).unwrap_or(0);
        if kind == "step/start" {
            let data = record(event.get("data"), "step/start")?;
            step = Some((
                data.get("turn").cloned().unwrap_or(Value::Null),
                data.get("step").cloned().unwrap_or(Value::Null),
            ));
        } else if kind == "step/end" || kind == "turn/end" {
            step = None;
        }
        if system {
            let data = record(event.get("data"), "system/message")?;
            let matches_step = step.as_ref().is_some_and(|(turn, step_value)| {
                data.get("turn") == Some(turn) && data.get("step") == Some(step_value)
            });
            if !matches_step {
                return Err(format_error("system/message does not match an open step"));
            }
            let operation = event.get("surfaceOp").cloned().unwrap_or(Value::Null);
            if has_surface && head.is_none() {
                return Err(format_error(
                    "system/message requires a protected first surface head",
                ));
            }
            if operation.as_str() == Some("append") {
                if !has_surface {
                    head = Some(seq);
                }
            } else if let Some(replace) = operation.as_object() {
                let start = replace.get("startSeq").and_then(Value::as_u64);
                let end = replace.get("endSeq").and_then(Value::as_u64);
                if start == head || end == head {
                    if start != head || end != head {
                        return Err(format_error(
                            "system/message must replace exactly the current system head",
                        ));
                    }
                    head = Some(seq);
                }
            }
        } else if is_surface_type(kind)
            && event.get("surfaceOp").and_then(Value::as_str) != Some("append")
        {
            if let Some(replace) = event.get("surfaceOp").and_then(Value::as_object) {
                let start = replace.get("startSeq").and_then(Value::as_u64);
                let end = replace.get("endSeq").and_then(Value::as_u64);
                if start == head || end == head {
                    return Err(format_error(
                        "surface replacement cannot shadow the protected system head",
                    ));
                }
            }
        }
        if kind == "compaction/prune" || kind == "compaction/summary" {
            if let Some(seqs) = event
                .get("data")
                .and_then(Value::as_object)
                .and_then(|data| data.get("shadowedSeqs"))
                .and_then(Value::as_array)
            {
                if seqs.iter().any(|shadowed| shadowed.as_u64() == head) {
                    return Err(format_error(
                        "compaction cannot shadow the protected system head",
                    ));
                }
            }
        }
        if is_surface_type(kind) {
            has_surface = true;
        }
        let mut projected = relationship_event(event);
        if is_surface_type(kind) && event.get("surfaceOp").and_then(Value::as_str) != Some("append")
        {
            if let Some(replacement) = event.get("surfaceOp").and_then(Value::as_object) {
                let mut frozen = Map::new();
                frozen.insert("op".into(), json!("replace"));
                if let Some(start) = replacement.get("startSeq") {
                    frozen.insert("start".into(), start.clone());
                }
                if let Some(end) = replacement.get("endSeq") {
                    frozen.insert("end".into(), end.clone());
                }
                projected.insert("surfaceOp".into(), Value::Object(frozen));
            }
        }
        events.push(projected);
    }
    let mut downgraded_header = artifact.header.clone();
    downgraded_header.insert("version".into(), json!(2));
    let relationship_artifact = SessionFormatArtifact {
        header: downgraded_header,
        inherited_event_count: artifact.inherited_event_count,
        events,
    };
    restore_released_v2_artifact(relationship_artifact, known_event_types)?;
    Ok(artifact)
}

/// Shared codec instance for catalog assembly.
pub fn released_v3_session_format_codec() -> Arc<ReleasedV3SessionFormatCodec> {
    Arc::new(ReleasedV3SessionFormatCodec)
}

/// Shared migration instance for catalog assembly.
pub fn session_format_v2_to_v3() -> Arc<SessionFormatV2ToV3Migration> {
    Arc::new(SessionFormatV2ToV3Migration)
}
