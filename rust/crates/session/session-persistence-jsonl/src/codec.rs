//! JSONL physical encoding, generation naming, and incremental torn-tail scanner.
//!
//! Matches `packages/session/session-persistence-jsonl/src/format.ts`.

use crate::paths::session_dir;
use dsh_core::events::{
    EventEnvelope, EventError, SESSION_FORMAT_VERSION, is_known_session_event_type,
    is_surface_event_type, validate_v4_row_admission,
};
use dsh_core::ids::{SessionId, SessionLogOffset, SessionSeq};
use dsh_core::seq_ranges::{decode_seq_ranges, encode_seq_ranges};
use dsh_core::session_header::{
    RETIRED_HEADER_FIELDS, SessionHeader, SessionOrigin, find_inherited_event_count,
    is_absolute_session_path,
};
use dsh_session_session_format::{
    SessionFormatError, SessionFormatRecovery, parse_session_format_log_filename,
    session_format_log_filename,
};
use dsh_session_session_persistence::{
    SessionPersistenceError, session_format_version_refusal, validate_create_header,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Physical encoding selected for JSONL session artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JsonlCompression {
    Zstd,
    None,
}

impl JsonlCompression {
    pub fn compression_suffix(self) -> &'static str {
        match self {
            Self::Zstd => ".zstd",
            Self::None => "",
        }
    }

    pub fn log_suffix(self) -> &'static str {
        match self {
            Self::Zstd => ".jsonl.zstd",
            Self::None => ".jsonl",
        }
    }
}

/// Canonical filename for one immutable Session format generation.
pub fn generation_log_filename(
    version: u64,
    compression: JsonlCompression,
) -> Result<String, SessionFormatError> {
    let base = session_format_log_filename(version)?;
    Ok(format!("{base}{}", compression.compression_suffix()))
}

/// Parse one canonical generation filename for the selected physical encoding.
pub fn parse_generation_log_filename(filename: &str, compression: JsonlCompression) -> Option<u64> {
    let suffix = compression.compression_suffix();
    let base = filename.strip_suffix(suffix)?;
    parse_session_format_log_filename(base)
}

/// Build one immutable Session format generation path.
pub fn generation_log_path(
    root: &Path,
    cwd: Option<&str>,
    id: &SessionId,
    version: u64,
    compression: JsonlCompression,
) -> Result<PathBuf, SessionPersistenceError> {
    let filename = generation_log_filename(version, compression)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))?;
    Ok(session_dir(root, cwd, id)?.join(filename))
}

/// Build the current generation's append target path for a Session.
pub fn log_path(
    root: &Path,
    cwd: Option<&str>,
    id: &SessionId,
    compression: JsonlCompression,
) -> Result<PathBuf, SessionPersistenceError> {
    generation_log_path(
        root,
        cwd,
        id,
        u64::from(SESSION_FORMAT_VERSION),
        compression,
    )
}

/// Physical first line of a v4 JSONL session log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JsonlHeaderLine {
    #[serde(rename = "type")]
    pub record_type: String,
    pub version: u32,
    pub id: SessionId,
    pub created_at: u64,
    pub is_seeded: bool,
    pub delegation_depth: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Serialize a logical `SessionHeader` as its JSONL line 1 (without trailing newline).
pub fn encode_header_line(
    header: &SessionHeader,
    inherited_event_count: Option<SessionLogOffset>,
) -> Result<String, SessionPersistenceError> {
    let _ = validate_create_header(header, inherited_event_count)?;
    let line = JsonlHeaderLine {
        record_type: "session".into(),
        version: header.version,
        id: header.id.clone(),
        created_at: header.created_at,
        is_seeded: header.is_seeded,
        delegation_depth: header.delegation_depth.unwrap_or(0),
        cwd: header.cwd.clone(),
        parent_session: header.parent_session.clone(),
        origin: header.origin,
        agent_preset: header.agent_preset.clone(),
    };
    serde_json::to_string(&line)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))
}

/// Parse and validate one JSONL header line (with or without trailing `\n`).
pub fn decode_header_line(raw: &[u8]) -> Result<SessionHeader, SessionPersistenceError> {
    let trimmed = raw.strip_suffix(b"\n").unwrap_or(raw);
    if trimmed.is_empty() {
        return Err(SessionPersistenceError::corruption(
            "empty or header-less session log",
        ));
    }
    let parsed: Value = serde_json::from_slice(trimmed).map_err(|_| {
        SessionPersistenceError::corruption("corrupt session log: header line is not valid JSON")
    })?;
    let Some(map) = parsed.as_object() else {
        return Err(SessionPersistenceError::corruption(
            "corrupt session log: first line is not a JSON object",
        ));
    };
    // Refuse foreign format version BEFORE structural checks.
    if let Some(version) = map.get("version").and_then(Value::as_u64)
        && version != u64::from(SESSION_FORMAT_VERSION)
    {
        let id = map.get("id").and_then(Value::as_str).unwrap_or("<unknown>");
        return Err(SessionPersistenceError::format_unsupported(
            session_format_version_refusal(id, version),
            None,
        ));
    }
    for &retired in RETIRED_HEADER_FIELDS {
        if map.contains_key(retired) {
            return Err(SessionPersistenceError::corruption(format!(
                "session header uses retired field \"{retired}\""
            )));
        }
    }
    let line: JsonlHeaderLine = serde_json::from_value(parsed).map_err(|_| {
        SessionPersistenceError::corruption(
            "corrupt session log: first line is not a session header",
        )
    })?;
    if line.record_type != "session" {
        return Err(SessionPersistenceError::corruption(
            "corrupt session log: first line is not a session header",
        ));
    }
    if let Some(cwd) = &line.cwd
        && !is_absolute_session_path(cwd)
    {
        return Err(SessionPersistenceError::corruption(
            "corrupt session log: first line is not a session header",
        ));
    }
    let header = SessionHeader {
        version: line.version,
        id: line.id,
        created_at: line.created_at,
        is_seeded: line.is_seeded,
        cwd: line.cwd,
        parent_session: line.parent_session,
        origin: line.origin,
        delegation_depth: Some(line.delegation_depth),
        agent_preset: line.agent_preset,
    };
    header
        .validate(None)
        .map_err(|err| SessionPersistenceError::corruption(err.to_string()))?;
    Ok(header)
}

/// Serialize one current event as a JSONL row (encoding `sourceEventSeqs` ranges).
pub fn encode_event_line(event: &EventEnvelope) -> Result<String, SessionPersistenceError> {
    let mut encoded = event.clone();
    if is_known_session_event_type(&event.kind)
        && is_surface_event_type(&event.kind)
        && let Some(sources) = &event.source_event_seqs
        && let Some(arr) = sources.as_array()
    {
        let mut seqs = Vec::with_capacity(arr.len());
        let mut all_valid = true;
        for item in arr {
            if let Some(seq) = item.as_u64().and_then(|n| SessionSeq::try_from(n).ok()) {
                seqs.push(seq);
            } else {
                all_valid = false;
                break;
            }
        }
        if all_valid {
            let ranges = encode_seq_ranges(&seqs);
            encoded.source_event_seqs = Some(
                serde_json::to_value(ranges)
                    .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))?,
            );
        }
    }
    serde_json::to_string(&encoded)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))
}

/// Serialize a batch of events as newline-joined JSONL rows (no trailing newline).
pub fn encode_event_lines(events: &[EventEnvelope]) -> Result<String, SessionPersistenceError> {
    let mut lines = Vec::with_capacity(events.len());
    for event in events {
        lines.push(encode_event_line(event)?);
    }
    Ok(lines.join("\n"))
}

/// Decode one JSONL event row, applying V4 admission and expanding `sourceEventSeqs` ranges.
pub fn decode_event_line(raw: &[u8]) -> Result<EventEnvelope, SessionPersistenceError> {
    let mut value: Value = serde_json::from_slice(raw)
        .map_err(|err| SessionPersistenceError::corruption(format!("invalid JSON event: {err}")))?;
    if let Err(err) = validate_v4_row_admission(&value) {
        return Err(match err {
            EventError::UnknownRequired(_) | EventError::LegacyFallbackHeader { .. } => {
                SessionPersistenceError::format_unsupported(err.to_string(), None)
            }
            other => SessionPersistenceError::corruption(other.to_string()),
        });
    }
    // Expand JSONL range-encoded `sourceEventSeqs` on known surface events.
    if let Some(map) = value.as_object_mut() {
        let kind = map.get("type").and_then(Value::as_str).unwrap_or("");
        let seq = map.get("seq").and_then(Value::as_u64).unwrap_or(0);
        if is_known_session_event_type(kind)
            && is_surface_event_type(kind)
            && let Some(sources) = map.get("sourceEventSeqs")
        {
            let expanded = decode_seq_ranges(sources, seq as usize).map_err(|err| {
                SessionPersistenceError::corruption(format!("invalid sourceEventSeqs: {err}"))
            })?;
            let flat: Vec<Value> = expanded.into_iter().map(|s| Value::from(s.get())).collect();
            map.insert("sourceEventSeqs".into(), Value::Array(flat));
        }
    }
    serde_json::from_value(value).map_err(|err| {
        SessionPersistenceError::corruption(format!("invalid event envelope: {err}"))
    })
}

/// Result of scanning a complete or torn JSONL session log.
#[derive(Debug, Clone)]
pub struct SessionLogScan {
    pub meta: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<EventEnvelope>,
    pub committed_bytes: usize,
}

/// Progress snapshot from `SessionLogScanner::checkpoint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionLogCheckpoint {
    pub input_bytes: usize,
    pub committed_bytes: usize,
    pub event_count: SessionLogOffset,
}

/// Incremental JSONL event scanner with torn-tail recovery.
///
/// Mirrors `SessionLogScanner` in `packages/session/session-persistence-jsonl/src/format.ts`.
pub struct SessionLogScanner {
    meta: SessionHeader,
    recovery: SessionFormatRecovery,
    events: Vec<EventEnvelope>,
    fragment: Vec<u8>,
    input_bytes: usize,
    committed_bytes: usize,
    event_line: usize,
    issue: Option<String>,
    finished: bool,
}

impl SessionLogScanner {
    /// Construct a scanner from the complete newline-terminated header record.
    pub fn new(
        header_record: &[u8],
        recovery: SessionFormatRecovery,
    ) -> Result<Self, SessionPersistenceError> {
        if header_record.is_empty()
            || header_record.last() != Some(&b'\n')
            || header_record.iter().position(|&b| b == b'\n') != Some(header_record.len() - 1)
        {
            return Err(SessionPersistenceError::corruption(
                "empty or header-less session log",
            ));
        }
        let meta = decode_header_line(header_record)?;
        let len = header_record.len();
        Ok(Self {
            meta,
            recovery,
            events: Vec::new(),
            fragment: Vec::new(),
            input_bytes: len,
            committed_bytes: len,
            event_line: 0,
            issue: None,
            finished: false,
        })
    }

    /// Feed the next raw plaintext chunk, retaining any incomplete trailing record.
    pub fn write(&mut self, chunk: &[u8]) -> Result<(), SessionPersistenceError> {
        if self.finished {
            return Err(SessionPersistenceError::InvalidArgument(
                "cannot write to a finished session log scanner".into(),
            ));
        }
        let chunk_start = self.input_bytes;
        self.input_bytes += chunk.len();
        let mut line_start = 0;
        while let Some(rel_nl) = chunk[line_start..].iter().position(|&b| b == b'\n') {
            let nl = line_start + rel_nl;
            let end_byte = chunk_start + nl + 1;
            if self.fragment.is_empty() {
                self.consume_event_line(&chunk[line_start..nl], end_byte)?;
            } else {
                self.fragment.extend_from_slice(&chunk[line_start..nl]);
                let line = std::mem::take(&mut self.fragment);
                self.consume_event_line(&line, end_byte)?;
            }
            line_start = nl + 1;
        }
        if line_start < chunk.len() {
            self.fragment.extend_from_slice(&chunk[line_start..]);
        }
        Ok(())
    }

    pub fn checkpoint(&self) -> SessionLogCheckpoint {
        SessionLogCheckpoint {
            input_bytes: self.input_bytes,
            committed_bytes: self.committed_bytes,
            event_count: SessionLogOffset::try_from(self.events.len() as u64)
                .unwrap_or(SessionLogOffset::ZERO),
        }
    }

    /// Finish scanning, ignoring any incomplete trailing record without `\n`.
    pub fn finish(mut self) -> Result<SessionLogScan, SessionPersistenceError> {
        self.finished = true;
        let inherited_event_count = find_inherited_event_count(&self.events);
        Ok(SessionLogScan {
            meta: self.meta,
            inherited_event_count,
            events: self.events,
            committed_bytes: self.committed_bytes,
        })
    }

    fn consume_event_line(
        &mut self,
        line: &[u8],
        end_byte: usize,
    ) -> Result<(), SessionPersistenceError> {
        self.event_line += 1;
        let raw_value: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(_) => {
                let msg = format!(
                    "corrupt session log: unparsable committed event at line {}",
                    self.event_line
                );
                if self.recovery == SessionFormatRecovery::Strict {
                    return Err(SessionPersistenceError::corruption(msg));
                }
                if self.issue.is_none() {
                    self.issue = Some(msg);
                }
                return Ok(());
            }
        };

        // Owned V4 structural refusals precede recoverable-tail suppression.
        if let Err(err) = validate_v4_row_admission(&raw_value) {
            return Err(match err {
                EventError::UnknownRequired(_) | EventError::LegacyFallbackHeader { .. } => {
                    SessionPersistenceError::format_unsupported(err.to_string(), None)
                }
                other => SessionPersistenceError::corruption(other.to_string()),
            });
        }

        let is_turn_end = raw_value.get("type").and_then(Value::as_str) == Some("turn/end");

        if let Some(prev_issue) = &self.issue {
            if is_turn_end {
                return Err(SessionPersistenceError::corruption(prev_issue.clone()));
            }
            return Ok(());
        }

        let envelope = match decode_event_line(line) {
            Ok(ev) => ev,
            Err(SessionPersistenceError::FormatUnsupported { message, location }) => {
                return Err(SessionPersistenceError::FormatUnsupported { message, location });
            }
            Err(err) => {
                let msg = format!(
                    "corrupt session log: invalid committed event at line {}: {err}",
                    self.event_line
                );
                if self.recovery == SessionFormatRecovery::Strict || is_turn_end {
                    return Err(SessionPersistenceError::corruption(msg));
                }
                self.issue = Some(msg);
                return Ok(());
            }
        };

        let expected_seq = SessionSeq::try_from(self.events.len() as u64).map_err(|_| {
            SessionPersistenceError::corruption("session log exceeds MAX_SAFE_INTEGER")
        })?;
        match envelope.validate_at(expected_seq) {
            Ok(_) => {
                self.events.push(envelope);
                self.committed_bytes = end_byte;
                Ok(())
            }
            Err(EventError::UnknownRequired(kind)) => {
                Err(SessionPersistenceError::format_unsupported(
                    format!(
                        "session \"{}\" contains event type \"{}\" (seq {}) unknown to this harness and not marked ignorable",
                        self.meta.id.as_str(),
                        kind,
                        envelope.seq.get()
                    ),
                    None,
                ))
            }
            Err(EventError::LegacyFallbackHeader { seq }) => {
                Err(SessionPersistenceError::format_unsupported(
                    format!(
                        "session \"{}\" contains a request/header event (seq {seq}) with the unsupported legacy reason \"fallback\"",
                        self.meta.id.as_str()
                    ),
                    None,
                ))
            }
            Err(err) => {
                let msg = format!(
                    "corrupt session log: invalid committed event at line {}: {err}",
                    self.event_line
                );
                if self.recovery == SessionFormatRecovery::Strict || is_turn_end {
                    return Err(SessionPersistenceError::corruption(msg));
                }
                self.issue = Some(msg);
                Ok(())
            }
        }
    }
}

/// Convenience wrapper scanning a complete or torn JSONL buffer in `Recoverable` mode.
pub fn scan_log(buffer: &[u8]) -> Result<SessionLogScan, SessionPersistenceError> {
    let Some(header_end) = buffer.iter().position(|&b| b == b'\n') else {
        return Err(SessionPersistenceError::corruption(
            "empty or header-less session log",
        ));
    };
    let mut scanner =
        SessionLogScanner::new(&buffer[..=header_end], SessionFormatRecovery::Recoverable)?;
    scanner.write(&buffer[header_end + 1..])?;
    scanner.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encodes_and_scans_v4_log_with_seq_ranges_and_torn_tail() {
        let header = SessionHeader::new(SessionId::from("s1"), 1725000000000);
        let h_line = encode_header_line(&header, None).unwrap();
        let e0 = EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 100,
            data: json!({"turn": 1}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        let e1 = EventEnvelope {
            kind: "user/message".into(),
            seq: SessionSeq::try_from(1).unwrap(),
            time: 101,
            data: json!({"content": "hi"}),
            ignorable: None,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
        };
        let e2 = EventEnvelope {
            kind: "assistant/message".into(),
            seq: SessionSeq::try_from(2).unwrap(),
            time: 102,
            data: json!({"turn": 1, "step": 0, "stream": []}),
            ignorable: None,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
        };
        let e3 = EventEnvelope {
            kind: "user/message".into(),
            seq: SessionSeq::try_from(3).unwrap(),
            time: 103,
            data: json!({"content": "compact"}),
            ignorable: None,
            surface_op: Some(json!({"op": "replace", "startSeq": 1, "endSeq": 2})),
            source_event_seqs: Some(json!([0, 1, 2])),
        };
        let line3 = encode_event_line(&e3).unwrap();
        // Verify range compression in wire JSONL.
        assert!(line3.contains("[[0,2]]"), "line3={line3}");

        let body = format!(
            "{h_line}\n{}\n{}\n{}\n{line3}\n{{\"type\":\"turn/end\",\"seq\":4",
            encode_event_line(&e0).unwrap(),
            encode_event_line(&e1).unwrap(),
            encode_event_line(&e2).unwrap(),
        );
        let scan = scan_log(body.as_bytes()).unwrap();
        assert_eq!(scan.events.len(), 4);
        // Verify range expansion back to flat array.
        assert_eq!(scan.events[3].source_event_seqs, Some(json!([0, 1, 2])));
        assert!(scan.committed_bytes < body.len());
    }

    #[test]
    fn refuses_future_version_before_shape_validation() {
        let future = b"{\"version\":99,\"id\":\"s1\",\"weird\":true}\n";
        assert!(matches!(
            scan_log(future),
            Err(SessionPersistenceError::FormatUnsupported { .. })
        ));
    }

    #[test]
    fn parses_generation_filenames_for_compression_modes() {
        assert_eq!(
            generation_log_filename(4, JsonlCompression::Zstd).unwrap(),
            "session.v4.jsonl.zstd"
        );
        assert_eq!(
            parse_generation_log_filename("session.v4.jsonl.zstd", JsonlCompression::Zstd),
            Some(4)
        );
        assert_eq!(
            parse_generation_log_filename("session.v4.jsonl.zstd", JsonlCompression::None),
            None
        );
        assert_eq!(
            parse_generation_log_filename("session.jsonl", JsonlCompression::None),
            Some(0)
        );
    }
}
