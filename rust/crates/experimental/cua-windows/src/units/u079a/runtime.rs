//! Host-owned connector and Agent connection protocol for the shared Windows helper.
//!
//! This module is the exact port of the wire protocol and diagnostics logic in
//! `native-runtime.ts`: frame admission, the hello handshake, cleanup-acknowledgement
//! detection, readiness validation, and exception-log tails. Process and pipe
//! orchestration (spawn ownership, socket wiring, disposal ordering) is integrated over
//! the subprocess and transport facades documented in [`super::transport`] and
//! [`super::windows_host`]; every behavior here is pure and exactly testable.

use dsh_prelude::serde_json;

use super::error::NativeError;

/// Private transport control frame, fixed encoding; operation replies pass through unchanged.
pub const CLOSED_FRAME: &[u8] = b"{\"type\":\"closed\"}\n";

/// Frame sent by an Agent when it releases its native connection state.
pub const CLOSE_FRAME: &[u8] = b"{\"type\":\"close\"}\n";

/// Readiness frames are newline-terminated JSON within a fixed byte budget.
pub const READINESS_BYTE_LIMIT: usize = 8192;

pub const ERR_EOF_BEFORE_READINESS: &str = "Helper ended before native readiness";
pub const ERR_READINESS_BYTE_LIMIT: &str = "Native readiness exceeded its byte limit";
pub const ERR_INVALID_READINESS_FRAME: &str = "Invalid native readiness frame";
pub const ERR_READINESS_IDENTITY: &str =
    "Windows helper readiness has another identity or unexpected output";
pub const ERR_PIPE_INSTANCE: &str = "Windows pipe belongs to another helper instance";
pub const ERR_UNSOLICITED_READINESS_DATA: &str = "Windows helper wrote unsolicited readiness data";
pub const ERR_CONNECT_TIMEOUT_HELPER: &str = "Windows helper did not become ready before connectTimeoutMs; check helper diagnostics and Windows application-control policy";
pub const ERR_CONNECT_TIMEOUT_CHANNEL: &str = "Windows native connection exceeded connectTimeoutMs; check helper diagnostics and Windows application-control policy";
pub const ERR_CONNECTION_CLOSING: &str = "Native connection is closing";
pub const ERR_CONNECTION_CLOSED_BEFORE_READY: &str = "Native connection closed before readiness";
pub const ERR_HELPER_CLOSED: &str = "Windows helper closed; select applications again";
pub const ERR_SHUTDOWN: &str = "Computer Use is shutting down";
pub const ERR_PIPE_EOF_WITHOUT_ACK: &str = "Windows pipe closed without cleanup acknowledgement";
pub const ERR_PIPE_ENDED_WITHOUT_ACK: &str =
    "Windows pipe ended without native cleanup acknowledgement";
pub const ERR_UNEXPECTED_CLEANUP_ACK: &str = "Unexpected Windows cleanup acknowledgement";
pub const ERR_PIPE_NO_ACK_DEADLINE: &str = "Windows pipe did not acknowledge cleanup";
pub const ERR_HELPER_PROCESS_RANGE: &str = "Windows helper process range did not exit";
pub const ERR_DISPOSED: &str = "Windows Computer Use is disposed";

/// Diagnostic when the helper exits before readiness, carrying collected stderr.
pub fn helper_exited_before_readiness_message(exit_code: Option<i32>, diagnostic: &str) -> String {
    let code = exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "null".to_string());
    let diagnostic = if diagnostic.trim().is_empty() {
        "no diagnostic output"
    } else {
        diagnostic.trim()
    };
    format!(
        "Windows helper exited before readiness ({code}): {diagnostic}. Check Windows application-control policy and helper signing."
    )
}

/// Diagnostic when the helper stops while Agents are connected.
pub fn helper_stopped_message(exit_code: Option<i32>, signal: Option<&str>) -> String {
    let code = exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "null".to_string());
    let signal = signal.unwrap_or("null");
    format!("Windows helper stopped ({code}, {signal}); select applications again")
}

/// Log tail size read for diagnostics.
pub const LOG_TAIL_BYTES: usize = 64 * 1024;

pub const LOG_TAIL_PREFIX: &str = "[Earlier log content omitted; showing the tail.]\n";

/// Read the Windows helper exception log tail exactly as `readWindowsLogTail`:
/// at most the last 64 KiB, with the head advanced past any partial UTF-8 character,
/// and an omission notice when content was dropped.
pub fn read_windows_log_tail(log_path: &std::path::Path) -> std::io::Result<String> {
    let bytes = std::fs::read(log_path)?;
    Ok(log_tail_of(&bytes))
}

/// Pure form of the log-tail transform, exactly matching the oracle's byte logic.
pub fn log_tail_of(bytes: &[u8]) -> String {
    let size = bytes.len();
    let start = size.saturating_sub(LOG_TAIL_BYTES);
    let tail = &bytes[start..];
    // A tail may start inside a UTF-8 character.
    let mut offset = 0;
    if start > 0 {
        while offset < tail.len() && (tail[offset] & 0xc0) == 0x80 {
            offset += 1;
        }
    }
    let contents = String::from_utf8_lossy(&tail[offset..]).into_owned();
    if start > 0 {
        format!("{LOG_TAIL_PREFIX}{contents}")
    } else {
        contents
    }
}

/// Incremental parser for one newline-terminated readiness frame, exactly as `firstFrame`.
///
/// Bytes accumulate only up to and including the first newline of the completing chunk;
/// the byte limit compares the accumulated frame bytes against 8192 before concatenation
/// of each piece, and the remainder of the completing chunk is preserved for the
/// operation parser.
#[derive(Default)]
pub struct FirstFrame {
    bytes: Vec<u8>,
}

/// Outcome of feeding one chunk.
#[derive(Debug)]
pub enum FirstFrameOutcome {
    /// More bytes are required.
    Pending,
    /// The frame completed: the parsed JSON value and the unconsumed rest of the chunk.
    Complete {
        value: serde_json::Value,
        rest: Vec<u8>,
    },
}

impl FirstFrame {
    pub fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    /// Feed one chunk. Mirrors the `data` handler: on completion the frame is decoded
    /// as fatal UTF-8 JSON without its trailing newline.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<FirstFrameOutcome, NativeError> {
        let newline = chunk.iter().position(|byte| *byte == b'\n');
        let size = newline.map_or(chunk.len(), |index| index + 1);
        if self.bytes.len() + size > READINESS_BYTE_LIMIT {
            return Err(NativeError::new(
                "NATIVE_PROTOCOL",
                ERR_READINESS_BYTE_LIMIT,
            ));
        }
        self.bytes.extend_from_slice(&chunk[..size]);
        let Some(newline_index) = newline else {
            return Ok(FirstFrameOutcome::Pending);
        };
        let frame = std::mem::take(&mut self.bytes);
        let text = frame[..frame.len() - 1].to_vec();
        let decoded = String::from_utf8(text).map_err(|error| {
            NativeError::with_cause(
                "NATIVE_PROTOCOL",
                ERR_INVALID_READINESS_FRAME,
                super::error::PlainError(error.to_string()),
            )
        })?;
        let value: serde_json::Value = serde_json::from_str(&decoded).map_err(|error| {
            NativeError::with_cause(
                "NATIVE_PROTOCOL",
                ERR_INVALID_READINESS_FRAME,
                super::error::PlainError(error.to_string()),
            )
        })?;
        Ok(FirstFrameOutcome::Complete {
            value,
            rest: chunk[newline_index + 1..].to_vec(),
        })
    }

    /// EOF or close before the frame completes.
    pub fn ended_error() -> NativeError {
        NativeError::new("NATIVE_EOF", ERR_EOF_BEFORE_READINESS)
    }
}

/// Required fields of the helper startup frame (`Started`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartedFrame {
    pub runtime_key: String,
    pub instance_id: String,
    pub endpoint: String,
    pub launcher_id: String,
}

fn nonempty_string(object: &serde_json::Value, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Parse and validate a startup frame exactly as `Started.parse`: unknown fields are
/// tolerated, `type` must be `ready` and `protocol` must be 1.
pub fn parse_started_frame(value: &serde_json::Value) -> Result<StartedFrame, NativeError> {
    if value.get("type").and_then(|v| v.as_str()) != Some("ready")
        || value.get("protocol").and_then(|v| v.as_u64()) != Some(1)
    {
        return Err(NativeError::new(
            "NATIVE_PROTOCOL",
            ERR_INVALID_READINESS_FRAME,
        ));
    }
    let (runtime_key, instance_id, endpoint, launcher_id) = match (
        nonempty_string(value, "runtimeKey"),
        nonempty_string(value, "instanceId"),
        nonempty_string(value, "endpoint"),
        nonempty_string(value, "launcherId"),
    ) {
        (Some(runtime_key), Some(instance_id), Some(endpoint), Some(launcher_id)) => {
            (runtime_key, instance_id, endpoint, launcher_id)
        }
        _ => {
            return Err(NativeError::new(
                "NATIVE_PROTOCOL",
                ERR_INVALID_READINESS_FRAME,
            ));
        }
    };
    Ok(StartedFrame {
        runtime_key,
        instance_id,
        endpoint,
        launcher_id,
    })
}

/// Admit the helper exactly as the post-readiness identity check: mismatched identity
/// or any trailing bytes in the completing chunk reject the startup.
pub fn validate_helper_readiness(
    started: &StartedFrame,
    expected_runtime_key: &str,
    expected_instance_id: &str,
    rest: &[u8],
) -> Result<(), NativeError> {
    if started.runtime_key != expected_runtime_key
        || started.launcher_id != expected_instance_id
        || !rest.is_empty()
    {
        return Err(NativeError::new("NATIVE_PROTOCOL", ERR_READINESS_IDENTITY));
    }
    Ok(())
}

/// Required fields of the pipe admission reply (`Ready`).
pub struct ReadyFrame {
    pub runtime_key: String,
    pub instance_id: String,
}

/// Parse the pipe admission reply; unknown fields such as `pid` are ignored.
pub fn parse_ready_frame(value: &serde_json::Value) -> Result<ReadyFrame, NativeError> {
    if value.get("type").and_then(|v| v.as_str()) != Some("ready")
        || value.get("protocol").and_then(|v| v.as_u64()) != Some(1)
    {
        return Err(NativeError::new(
            "NATIVE_PROTOCOL",
            ERR_INVALID_READINESS_FRAME,
        ));
    }
    match (
        nonempty_string(value, "runtimeKey"),
        nonempty_string(value, "instanceId"),
    ) {
        (Some(runtime_key), Some(instance_id)) => Ok(ReadyFrame {
            runtime_key,
            instance_id,
        }),
        _ => Err(NativeError::new(
            "NATIVE_PROTOCOL",
            ERR_INVALID_READINESS_FRAME,
        )),
    }
}

/// Admit the pipe exactly as the Agent handshake identity check.
pub fn validate_pipe_instance(
    accepted: &ReadyFrame,
    expected: &StartedFrame,
) -> Result<(), NativeError> {
    if accepted.runtime_key != expected.runtime_key || accepted.instance_id != expected.instance_id
    {
        return Err(NativeError::new("NATIVE_PROTOCOL", ERR_PIPE_INSTANCE));
    }
    Ok(())
}

/// Per-connection limits carried in the hello frame, in exact oracle key order.
#[derive(Clone, Debug)]
pub struct HelloConfig {
    pub max_request_bytes: u64,
    pub max_response_bytes: u64,
    pub ax_timeout_ms: u64,
    pub text_event_interval_ms: f64,
    pub screenshot_timeout_ms: u64,
    pub timeout_ms: u64,
    pub grace_ms: u64,
    pub poll_interval_ms: u64,
    pub launch_wait_ms: u64,
    pub max_click_hold_ms: u64,
}

/// Serialize the hello frame exactly as `JSON.stringify` of the oracle object literal:
/// insertion key order is wire-significant because fixtures compare digests of frames.
pub fn hello_frame_json(runtime_key: &str, config: &HelloConfig) -> String {
    let text_event = if config.text_event_interval_ms.fract() == 0.0 {
        serde_json::Number::from(config.text_event_interval_ms as u64).to_string()
    } else {
        serde_json::Number::from_f64(config.text_event_interval_ms)
            .map(|n| n.to_string())
            .unwrap_or_else(|| "0".to_string())
    };
    format!(
        "{{\"type\":\"hello\",\"protocol\":1,\"runtimeKey\":{},\"config\":{{\"maxRequestBytes\":{},\"maxResponseBytes\":{},\"axTimeoutMs\":{},\"textEventIntervalMs\":{},\"screenshotTimeoutMs\":{},\"timeoutMs\":{},\"graceMs\":{},\"pollIntervalMs\":{},\"launchWaitMs\":{},\"maxClickHoldMs\":{}}}}}",
        serde_json::to_string(runtime_key).unwrap_or_else(|_| "\"\"".to_string()),
        config.max_request_bytes,
        config.max_response_bytes,
        config.ax_timeout_ms,
        text_event,
        config.screenshot_timeout_ms,
        config.timeout_ms,
        config.grace_ms,
        config.poll_interval_ms,
        config.launch_wait_ms,
        config.max_click_hold_ms,
    )
}

/// Incremental cleanup-acknowledgement detector, exactly the `receive` logic:
/// control bytes are tracked only while their buffered length stays within the closed
/// frame length, so operation payloads are never buffered; every newline re-arms the
/// detector. Feed chunks in order and inspect outcomes per newline.
pub struct ClosedFrameDetector {
    prefix: Option<Vec<u8>>,
}

/// One newline-completed control observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosedFrameEvent {
    /// The exact closed frame arrived on this line.
    Acknowledged,
    /// Some other newline-terminated content arrived.
    OtherLine,
}

impl Default for ClosedFrameDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl ClosedFrameDetector {
    pub fn new() -> Self {
        Self {
            prefix: Some(Vec::new()),
        }
    }

    /// Feed one chunk, returning one event per completed line in order.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<ClosedFrameEvent> {
        let mut events = Vec::new();
        let mut offset = 0;
        while offset < chunk.len() {
            let newline = chunk[offset..].iter().position(|byte| *byte == b'\n');
            let end = newline.map_or(chunk.len(), |index| offset + index + 1);
            let piece = &chunk[offset..end];
            if let Some(prefix) = self.prefix.take() {
                if prefix.len() + piece.len() <= CLOSED_FRAME.len() {
                    let mut combined = prefix;
                    combined.extend_from_slice(piece);
                    self.prefix = Some(combined);
                } else {
                    self.prefix = None;
                }
            }
            if newline.is_some() {
                if self.prefix.as_deref() == Some(CLOSED_FRAME) {
                    events.push(ClosedFrameEvent::Acknowledged);
                } else {
                    events.push(ClosedFrameEvent::OtherLine);
                }
                self.prefix = Some(Vec::new());
            }
            offset = end;
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello_config() -> HelloConfig {
        HelloConfig {
            max_request_bytes: 1_048_576,
            max_response_bytes: 1_048_576,
            ax_timeout_ms: 3000,
            text_event_interval_ms: 0.0,
            screenshot_timeout_ms: 5000,
            timeout_ms: 30_000,
            grace_ms: 3000,
            poll_interval_ms: 25,
            launch_wait_ms: 750,
            max_click_hold_ms: 10_000,
        }
    }

    #[test]
    fn hello_frame_matches_oracle_key_order() {
        let json = hello_frame_json("digest", &hello_config());
        assert_eq!(
            json,
            "{\"type\":\"hello\",\"protocol\":1,\"runtimeKey\":\"digest\",\"config\":{\"maxRequestBytes\":1048576,\"maxResponseBytes\":1048576,\"axTimeoutMs\":3000,\"textEventIntervalMs\":0,\"screenshotTimeoutMs\":5000,\"timeoutMs\":30000,\"graceMs\":3000,\"pollIntervalMs\":25,\"launchWaitMs\":750,\"maxClickHoldMs\":10000}}"
        );
    }

    #[test]
    fn first_frame_parses_split_frames_and_preserves_rest() {
        let mut parser = FirstFrame::new();
        let text = "{\"type\":\"ready\",\"protocol\":1,\"runtimeKey\":\"k\",\"instanceId\":\"i\",\"endpoint\":\"e\",\"launcherId\":\"l\"}\nextra";
        assert!(matches!(
            parser.feed(&text.as_bytes()[..5]).unwrap(),
            FirstFrameOutcome::Pending
        ));
        match parser.feed(&text.as_bytes()[5..]).unwrap() {
            FirstFrameOutcome::Complete { value, rest } => {
                assert_eq!(value["runtimeKey"], "k");
                assert_eq!(rest, b"extra");
            }
            FirstFrameOutcome::Pending => panic!("frame should complete"),
        }
    }

    #[test]
    fn first_frame_enforces_the_byte_limit() {
        let mut parser = FirstFrame::new();
        let chunk = vec![b'x'; 8193];
        let error = parser.feed(&chunk).unwrap_err();
        assert_eq!(error.code, "NATIVE_PROTOCOL");
        assert!(error.message.contains(ERR_READINESS_BYTE_LIMIT));
    }

    #[test]
    fn first_frame_allows_exactly_8192_bytes() {
        let mut parser = FirstFrame::new();
        // 8191 bytes plus newline is exactly at the limit and completes as a frame;
        // the content is not valid JSON, so the failure must not be the byte limit.
        let mut frame = vec![b'x'; 8191];
        frame.push(b'\n');
        let error = parser.feed(&frame).unwrap_err();
        assert!(
            error.message.contains(ERR_INVALID_READINESS_FRAME),
            "{}",
            error.message
        );
    }

    #[test]
    fn first_frame_rejects_invalid_utf8_and_malformed_json() {
        let mut parser = FirstFrame::new();
        assert!(parser.feed(&[255, b'\n']).is_err());
        let mut parser = FirstFrame::new();
        let error = parser.feed(b"{bad}\n").unwrap_err();
        assert!(error.message.contains(ERR_INVALID_READINESS_FRAME));
    }

    #[test]
    fn started_frames_validate_required_nonempty_fields() {
        let value = serde_json::json!({
            "type": "ready", "protocol": 1, "runtimeKey": "k", "instanceId": "i",
            "endpoint": "e", "launcherId": "l", "pid": 100, "extra": true
        });
        let started = parse_started_frame(&value).unwrap();
        assert_eq!(started.endpoint, "e");
        for mutated in [
            serde_json::json!({"type": "ready", "protocol": 1, "runtimeKey": "", "instanceId": "i", "endpoint": "e", "launcherId": "l"}),
            serde_json::json!({"type": "ready", "protocol": 2, "runtimeKey": "k", "instanceId": "i", "endpoint": "e", "launcherId": "l"}),
            serde_json::json!({"type": "other", "protocol": 1, "runtimeKey": "k", "instanceId": "i", "endpoint": "e", "launcherId": "l"}),
        ] {
            assert!(parse_started_frame(&mutated).is_err());
        }
    }

    #[test]
    fn readiness_identity_rejects_mismatch_and_trailing_bytes() {
        let started = StartedFrame {
            runtime_key: "k".into(),
            instance_id: "i".into(),
            endpoint: "e".into(),
            launcher_id: "l".into(),
        };
        assert!(validate_helper_readiness(&started, "k", "l", &[]).is_ok());
        assert!(validate_helper_readiness(&started, "other", "l", &[]).is_err());
        assert!(validate_helper_readiness(&started, "k", "other", &[]).is_err());
        assert!(validate_helper_readiness(&started, "k", "l", b"extra").is_err());
    }

    #[test]
    fn pipe_instance_check_ignores_extra_metadata() {
        let started = StartedFrame {
            runtime_key: "k".into(),
            instance_id: "i".into(),
            endpoint: "e".into(),
            launcher_id: "l".into(),
        };
        let accepted = parse_ready_frame(&serde_json::json!({
            "type": "ready", "protocol": 1, "runtimeKey": "k", "instanceId": "i", "pid": 999, "extra": true
        }))
        .unwrap();
        assert!(validate_pipe_instance(&accepted, &started).is_ok());
        let wrong = parse_ready_frame(&serde_json::json!({
            "type": "ready", "protocol": 1, "runtimeKey": "k", "instanceId": "other"
        }))
        .unwrap();
        let error = validate_pipe_instance(&wrong, &started).unwrap_err();
        assert!(error.message.contains(ERR_PIPE_INSTANCE));
    }

    #[test]
    fn closed_frame_detection_handles_fragmented_control() {
        let mut detector = ClosedFrameDetector::new();
        assert!(detector.feed(b"{\"type\":").is_empty());
        assert_eq!(
            detector.feed(b"\"closed\"}\n"),
            vec![ClosedFrameEvent::Acknowledged]
        );
    }

    #[test]
    fn closed_frame_detection_does_not_buffer_operation_payloads() {
        let mut detector = ClosedFrameDetector::new();
        // A long operation line never accumulates in the control detector and never acks.
        let events =
            detector.feed(b"{\"id\":\"two\",\"result\":\"a long fragmented operation payload\"}\n");
        assert_eq!(events, vec![ClosedFrameEvent::OtherLine]);
        // Interleaved fragmentation across chunk boundaries still recognizes the control.
        assert!(detector.feed(b"{\"type\":").is_empty());
        assert_eq!(
            detector.feed(b"\"closed\"}\n"),
            vec![ClosedFrameEvent::Acknowledged]
        );
    }

    #[test]
    fn closed_frame_detection_rearms_after_each_newline() {
        let mut detector = ClosedFrameDetector::new();
        let events = detector.feed(b"garbage line that is long\n{\"type\":\"closed\"}\n");
        assert_eq!(
            events,
            vec![ClosedFrameEvent::OtherLine, ClosedFrameEvent::Acknowledged]
        );
    }

    #[test]
    fn log_tail_reads_small_logs_verbatim() {
        assert_eq!(log_tail_of(b"line one\nline two\n"), "line one\nline two\n");
    }

    #[test]
    fn log_tail_omits_early_content_with_the_notice() {
        let mut bytes = vec![b'x'; LOG_TAIL_BYTES + 10];
        bytes.extend_from_slice("tail".as_bytes());
        let tail = log_tail_of(&bytes);
        assert!(tail.starts_with(LOG_TAIL_PREFIX), "{tail}");
        assert!(tail.ends_with("tail"));
    }

    #[test]
    fn log_tail_skips_partial_utf8_at_the_cut() {
        // 'é' is two bytes 0xC3 0xA9; cutting between them must drop the continuation byte.
        let mut bytes = vec![b'a'; LOG_TAIL_BYTES];
        bytes.push(0xC3);
        bytes.push(0xA9);
        let tail = log_tail_of(&bytes);
        assert!(tail.starts_with(LOG_TAIL_PREFIX));
        assert!(tail.ends_with('é'), "{tail}");
    }

    #[test]
    fn exit_messages_match_the_oracle() {
        assert_eq!(
            helper_exited_before_readiness_message(Some(1), "policy refused"),
            "Windows helper exited before readiness (1): policy refused. Check Windows application-control policy and helper signing."
        );
        assert_eq!(
            helper_exited_before_readiness_message(Some(1), "  "),
            "Windows helper exited before readiness (1): no diagnostic output. Check Windows application-control policy and helper signing."
        );
        assert_eq!(
            helper_stopped_message(Some(0), None),
            "Windows helper stopped (0, null); select applications again"
        );
    }

    #[test]
    fn log_attachment_appends_the_exact_format() {
        let mut error = NativeError::new("NATIVE_IO", "boom");
        error.attach_windows_log("/helper/dsh-cua-windows.log", "trace");
        assert_eq!(
            error.message,
            "NATIVE_IO: boom\nWindows CUA exception log (/helper/dsh-cua-windows.log):\ntrace"
        );
    }
}
