//! Append historical child facts after converting V3 source events to V4.

use super::common::*;
use super::content::migrate_v3_event_content;
use super::facts::{catalog_fact, child_catalog_fact, child_catalog_source, child_catalog_subject};
use super::references::remap_v3_references;
use super::sources::{map_event_messages, rewrite_v3_message_source};
use super::tool_role::lift_tool_result;
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{
    SessionFormatEvent, SessionFormatEventRun, SessionFormatHeader, SessionFormatJsonObject,
    SessionFormatMigration, SessionFormatMigrationContext, SessionFormatMigrationStage,
    SessionFormatMigrationStageInput, unsupported_migration,
};

/// First-party event names understood by the released V3 reader.
pub fn released_v3_event_type(kind: &str) -> bool {
    matches!(
        kind,
        "agent-preset/selected"
            | "agent/inbox/spliced"
            | "approval/asked"
            | "approval/decided"
            | "approval/policy"
            | "assistant/attempt"
            | "assistant/message"
            | "command/done"
            | "command/run"
            | "compaction/end"
            | "compaction/prune"
            | "compaction/start"
            | "compaction/summary"
            | "deliverables/presented"
            | "feedback/message-delete"
            | "feedback/message-put"
            | "feedback/record"
            | "goal/change"
            | "hook/invoked"
            | "hook/result"
            | "image/offload"
            | "llm/retry"
            | "llm/retry-started"
            | "model/selection"
            | "permission/preset"
            | "plan/mode"
            | "request/context"
            | "request/header"
            | "sandbox/mode"
            | "schedule/change"
            | "session-log-deepseek/delivery-accepted"
            | "session/end-seed"
            | "session/title"
            | "session/title-llm-request"
            | "step/end"
            | "step/start"
            | "subagent/catalog"
            | "subagent/descriptor"
            | "subagent/model-selection-policy"
            | "system/message"
            | "team/member"
            | "team/message/delivered"
            | "team/message/queued"
            | "team/task"
            | "todo/write"
            | "tool-workflow/agent-end"
            | "tool-workflow/agent-start"
            | "tool-workflow/run-end"
            | "tool-workflow/run-start"
            | "tool/call"
            | "tool/ptc-dispatch"
            | "tool/ptc-dispatch-start"
            | "tool/result"
            | "turn/end"
            | "turn/start"
            | "user/message"
            | "web/deepseek-search-llm-request"
            | "workspace/changes"
    )
}

/// Keep unknown ignorable events opaque after header promotion.
pub fn namespace_v3_opaque_event(event: &SessionFormatEvent) -> SessionFormatEvent {
    if event.get("ignorable") == Some(&json!(true)) && !released_v3_event_type(event_type(event)) {
        let mut out = event.clone();
        out.insert(
            "type".into(),
            json!(format!("plugin:{}", event_type(event))),
        );
        out.insert("ignorable".into(), json!(true));
        out
    } else {
        event.clone()
    }
}

pub fn assert_released_v3_header(header: &SessionFormatHeader) -> Result<(), SessionFormatError> {
    exact_keys(
        header,
        &["version", "id", "createdAt", "isSeeded", "delegationDepth"],
        &["cwd", "parentSession", "origin", "agentPreset"],
        "format v3 header",
    )?;
    if header.get("version") != Some(&json!(3)) {
        return Err(format_error("expected format v3 header"));
    }
    count(header.get("createdAt"), "format v3 header createdAt")?;
    count(
        header.get("delegationDepth"),
        "format v3 header delegationDepth",
    )?;
    if !header.get("id").is_some_and(Value::is_string)
        || !header.get("isSeeded").is_some_and(Value::is_boolean)
    {
        return Err(format_error(
            "format v3 header id/isSeeded have invalid types",
        ));
    }
    if let Some(cwd) = header.get("cwd") {
        let cwd = string(cwd, "format v3 header cwd")?;
        if !std::path::Path::new(cwd).is_absolute() {
            return Err(format_error("format v3 header cwd must be absolute"));
        }
    }
    Ok(())
}

/// Validate the exact native V4 logical header.
pub fn assert_released_v4_header(header: &SessionFormatHeader) -> Result<(), SessionFormatError> {
    exact_keys(
        header,
        &["version", "id", "createdAt", "isSeeded", "delegationDepth"],
        &["cwd", "parentSession", "origin", "agentPreset"],
        "format v4 header",
    )?;
    if header.get("version") != Some(&json!(4)) {
        return Err(format_error("expected format v4 header"));
    }
    count(header.get("createdAt"), "format v4 header createdAt")?;
    count(
        header.get("delegationDepth"),
        "format v4 header delegationDepth",
    )?;
    if !header.get("id").is_some_and(Value::is_string)
        || !header.get("isSeeded").is_some_and(Value::is_boolean)
    {
        return Err(format_error(
            "format v4 header id/isSeeded have invalid types",
        ));
    }
    if let Some(cwd) = header.get("cwd") {
        let cwd = string(cwd, "format v4 header cwd")?;
        if !std::path::Path::new(cwd).is_absolute() {
            return Err(format_error("format v4 header cwd must be absolute"));
        }
    }
    for key in ["parentSession", "agentPreset"] {
        if let Some(value) = header.get(key) {
            string(value, &format!("format v4 header {key}"))?;
        }
    }
    if let Some(origin) = header.get("origin") {
        if origin != &json!("subagent") {
            return Err(format_error("format v4 header origin must be \"subagent\""));
        }
    }
    Ok(())
}

/// Header-only migration declaration. Body restoration requires explicit child evidence.
pub struct SessionFormatV3ToV4Migration {
    children: Option<Vec<Value>>,
}

impl SessionFormatV3ToV4Migration {
    pub fn header_only() -> Self {
        Self { children: None }
    }
}

/// Bind one parent's historical child evidence to its V3→V4 migration.
pub fn create_session_format_v3_to_v4(children: Vec<Value>) -> SessionFormatV3ToV4Migration {
    SessionFormatV3ToV4Migration {
        children: Some(children),
    }
}

impl SessionFormatMigration for SessionFormatV3ToV4Migration {
    fn name(&self) -> &str {
        "@deepseek-ai/dsh-session-format-v3-to-v4"
    }
    fn from_version(&self) -> u64 {
        3
    }
    fn to_version(&self) -> u64 {
        4
    }
    fn migrate_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<SessionFormatHeader, SessionFormatError> {
        assert_released_v3_header(header)?;
        let mut out = header.clone();
        out.insert("version".into(), json!(4));
        Ok(out)
    }
    fn create_stage(
        &self,
        input: SessionFormatMigrationStageInput,
    ) -> Result<Box<dyn SessionFormatMigrationStage>, SessionFormatError> {
        let Some(children) = &self.children else {
            return Err(unsupported_migration(
                "V3 catalog migration requires explicit historical child facts, including an empty array for a parent without children",
            ));
        };
        let mut candidates = Vec::with_capacity(children.len());
        for child in children {
            candidates.push(child_catalog_source(child)?);
        }
        candidates.sort_by(|left, right| {
            let lt = left
                .get("childCreatedAt")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let rt = right
                .get("childCreatedAt")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            lt.cmp(&rt).then_with(|| {
                left.get("childId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .cmp(right.get("childId").and_then(Value::as_str).unwrap_or(""))
            })
        });
        let seeded = input.source_header.get("isSeeded") == Some(&json!(true));
        Ok(Box::new(ReleasedV3ToV4Stage {
            input,
            candidates,
            catalogs: Vec::new(),
            cut: if seeded { None } else { Some(0) },
            source_cut: if seeded { None } else { Some(0) },
            mapping: Vec::new(),
            turn: None,
            step_open: false,
            next_turn_spliced: false,
            next_seq: 0,
            time: 0,
            foreign_delivery_seq: None,
        }))
    }
    fn validate_target_header(
        &self,
        header: &SessionFormatHeader,
    ) -> Result<(), SessionFormatError> {
        assert_released_v4_header(header)
    }
}

struct ReleasedV3ToV4Stage {
    input: SessionFormatMigrationStageInput,
    candidates: Vec<SessionFormatJsonObject>,
    catalogs: Vec<Value>,
    cut: Option<u64>,
    source_cut: Option<u64>,
    mapping: Vec<u64>,
    turn: Option<u64>,
    step_open: bool,
    next_turn_spliced: bool,
    next_seq: u64,
    time: i64,
    foreign_delivery_seq: Option<u64>,
}

impl ReleasedV3ToV4Stage {
    fn observe_restart(&mut self, event: &SessionFormatEvent) -> Option<u64> {
        let data = event_data(event);
        let event_turn = data.get("turn").and_then(Value::as_u64);
        let interrupted = if event_type(event) == "turn/start"
            && self.turn.is_some()
            && !self.step_open
            && self.next_turn_spliced
            && event_turn == self.turn.map(|turn| turn + 1)
        {
            self.turn
        } else {
            None
        };
        self.next_turn_spliced = event_type(event) == "agent/inbox/spliced"
            && data.get("target") == Some(&json!("next-turn"))
            && data
                .get("inserted")
                .and_then(Value::as_array)
                .is_some_and(|v| !v.is_empty());
        match event_type(event) {
            "turn/start" => self.turn = event_turn,
            "turn/end" => self.turn = None,
            "step/start" => self.step_open = true,
            "step/end" => self.step_open = false,
            _ => {}
        }
        interrupted
    }
}

impl SessionFormatMigrationStage for ReleasedV3ToV4Stage {
    fn header_inherited_event_count(&self) -> Option<u64> {
        if self.input.source_header.get("isSeeded") == Some(&json!(true)) {
            None
        } else {
            Some(0)
        }
    }

    fn transform_event(
        &mut self,
        event: SessionFormatEvent,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        if event_seq(&event) != self.mapping.len() as u64 {
            return Err(format_error("V3 source events must be dense"));
        }
        if let Some(interrupted) = self.observe_restart(&event) {
            let generated = make_event(
                "turn/end",
                self.next_seq,
                event_time(&event),
                json!({"turn": interrupted, "reason": {"kind":"interrupted"}}),
            );
            self.next_seq += 1;
            context.emit_event(generated);
        }
        let target_seq = self.next_seq;
        self.next_seq += 1;
        self.time = event_time(&event);
        let data = event_data(&event);
        if event_type(&event) == "session/end-seed" && data.get("inherited") == Some(&json!(true)) {
            if self.input.source_header.get("isSeeded") != Some(&json!(true)) {
                return Err(format_error(
                    "unseeded format v3 Session contains an inherited end-seed marker",
                ));
            }
            self.source_cut = Some(event_seq(&event));
            self.cut = Some(target_seq);
            self.catalogs.clear();
        } else if event_type(&event) == "subagent/catalog" {
            self.catalogs
                .push(event.get("data").cloned().unwrap_or(Value::Null));
        }
        let delivery_id = validate_delivery_accepted(&event, 3)?;
        if event_type(&event) == "session-log-deepseek/delivery-accepted" {
            if data.get("sessionFormatVersion") == Some(&json!(4)) {
                return Err(unsupported_migration(
                    "format v3 delivery marker claims target format v4",
                ));
            }
            if delivery_id.is_some_and(|id| {
                Some(id) != self.input.source_header.get("id").and_then(Value::as_str)
            }) {
                self.foreign_delivery_seq = Some(event_seq(&event));
            }
        }
        let opaque = namespace_v3_opaque_event(&event);
        if opaque != event {
            self.mapping.push(target_seq);
            if event_seq(&opaque) == target_seq {
                context.emit_event(opaque);
            } else {
                let mut out = opaque;
                out.insert("seq".into(), json!(target_seq));
                context.emit_event(out);
            }
            return Ok(());
        }
        if !released_v3_event_type(event_type(&event)) {
            return Err(unsupported_migration(format!(
                "format v3 contains unknown event type {} at seq {}",
                json!(event_type(&event)),
                event_seq(&event)
            )));
        }
        let remapped = remap_v3_references(&event, target_seq, &self.mapping)?;
        self.mapping.push(target_seq);
        let rewritten = map_event_messages(&remapped, |mut message| {
            if let Some(source) = message.get("source").and_then(Value::as_object).cloned() {
                let converted =
                    rewrite_v3_message_source(&source, event_seq(&event), message.get("role"))?;
                if converted != source {
                    message.insert("source".into(), Value::Object(converted));
                }
            }
            Ok(message)
        })?;
        let lifted = lift_tool_result(&rewritten)?;
        context.emit_event(migrate_v3_event_content(&lifted)?);
        Ok(())
    }

    fn transform_run(
        &mut self,
        run: Box<dyn SessionFormatEventRun>,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<(), SessionFormatError> {
        for event in run.expand() {
            self.transform_event(event, context)?;
        }
        Ok(())
    }

    fn finish(
        &mut self,
        context: &mut dyn SessionFormatMigrationContext,
    ) -> Result<u64, SessionFormatError> {
        let cut = count(
            self.cut.map(Value::from).as_ref(),
            "V3 inherited event count",
        )?;
        let source_cut = count(
            self.source_cut.map(Value::from).as_ref(),
            "V3 source inherited event count",
        )?;
        let mut existing = std::collections::HashMap::new();
        for data in &self.catalogs {
            let fact = catalog_fact(data, "subagent/catalog")?;
            let id = fact
                .get("childId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if existing.insert(id.clone(), fact).is_some() {
                return Err(unsupported_migration(format!(
                    "duplicate catalog child {id}"
                )));
            }
        }
        if let Some(expected) = self.input.source_inherited_event_count {
            if source_cut != expected {
                return Err(format_error(
                    "format v3 inherited cut disagrees with its source marker",
                ));
            }
        }
        if let Some(foreign) = self.foreign_delivery_seq {
            if !self.input.source_header.contains_key("parentSession") || foreign >= source_cut {
                return Err(format_error(
                    "current-generation delivery marker names the wrong Session",
                ));
            }
        }
        for source in &self.candidates {
            let id = source
                .get("childId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let fact = child_catalog_fact(source)?;
            if let Some(existing_fact) = existing.get(&id) {
                if existing_fact.get("childCreatedAt") != source.get("childCreatedAt") {
                    return Err(unsupported_migration(format!(
                        "{} conflicts with its parent catalog",
                        child_catalog_subject(source)
                    )));
                }
                if let Some(fact) = &fact {
                    if ["mode", "label"]
                        .iter()
                        .any(|key| existing_fact.get(*key) != fact.get(*key))
                    {
                        return Err(unsupported_migration(format!(
                            "{} conflicts with its parent catalog",
                            child_catalog_subject(source)
                        )));
                    }
                }
                continue;
            }
            let entry = fact.unwrap_or_else(|| {
                let mut fact = SessionFormatJsonObject::new();
                fact.insert("version".into(), json!(1));
                fact.insert("childId".into(), json!(id));
                fact.insert(
                    "childCreatedAt".into(),
                    source.get("childCreatedAt").cloned().unwrap_or(Value::Null),
                );
                fact.insert("mode".into(), json!("unknown"));
                fact
            });
            existing.insert(id, entry.clone());
            context.emit_event(make_event(
                "subagent/catalog",
                self.next_seq,
                self.time,
                Value::Object(entry),
            ));
            self.next_seq += 1;
        }
        Ok(cut)
    }
}

/// Validate delivery generation and active-generation coordinates.
pub fn validate_delivery_accepted(
    event: &SessionFormatEvent,
    current_version: u64,
) -> Result<Option<&str>, SessionFormatError> {
    if event_type(event) != "session-log-deepseek/delivery-accepted" {
        return Ok(None);
    }
    let data_value = event.get("data").unwrap_or(&Value::Null);
    let data = object(data_value, "delivery-accepted data")?;
    let version = match data.get("sessionFormatVersion") {
        Some(value) => count(Some(value), "delivery sessionFormatVersion")?,
        None => 0,
    };
    if version != current_version {
        return Ok(None);
    }
    let through = count(data.get("throughSeq"), "delivery throughSeq")?;
    if through >= event_seq(event) {
        return Err(format_error("delivery throughSeq must precede its marker"));
    }
    let id = data.get("sessionId").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return Err(format_error("delivery requires a nonempty Session id"));
    }
    Ok(data.get("sessionId").and_then(Value::as_str))
}
