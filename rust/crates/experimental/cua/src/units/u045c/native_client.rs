//! Agent-scoped JSONL requests over a connection to the shared native helper.
//!
//! Port of `native-client.ts`. Rust's `&mut self` request admission replaces the
//! runtime `NATIVE_BUSY` check for concurrent callers; the cancellation, timeout,
//! grace, diagnostic-buffer, byte-limit and wire-validation semantics are exact.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio;

use super::error::NativeError;

pub const SCREENSHOT_PREFIX: &str = "[cua-screenshot] ";
const DIAGNOSTIC_BUDGET_BYTES: usize = 8192;
const DISCARDED_MARKER: &str =
    "[Earlier screenshot diagnostic records were discarded from the bounded diagnostic buffer.]";

/// Resolved helper executable and bounded process/response configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeClientConfig {
    pub helper_path: String,
    pub cwd: String,
    pub timeout_ms: u64,
    pub connect_timeout_ms: u64,
    pub screenshot_timeout_ms: u64,
    pub ax_timeout_ms: u64,
    pub max_request_bytes: usize,
    pub max_response_bytes: usize,
    pub grace_ms: u64,
    pub text_event_interval_ms: f64,
    pub max_click_hold_ms: u64,
}

/// One Agent's ordered connection to native operations and cleanup acknowledgement.
///
/// This trait is the narrow cross-lane facade for the platform-owned subprocess
/// channel (`cua-macos`/`cua-windows` lanes): implementors carry the helper stdin
/// write path, stdout chunk stream, process completion and closure semantics.
#[async_trait]
pub trait NativeChannel: Send {
    /// Write one frame to helper stdin; failure invalidates the connection.
    /// Implementors synchronize internally so reads, writes and completion can be
    /// awaited concurrently on one connection.
    async fn write(&self, data: &[u8]) -> Result<(), String>;
    /// Receive the next stdout chunk; `None` means end-of-stream.
    async fn recv(&self) -> Option<Vec<u8>>;
    /// Completion after the connection's owned startup processes close.
    async fn done(&self) -> Result<(), String>;
    /// Stop writes and release this connection's native state.
    fn close(&self);
    /// Completion after the connection and its owned startup processes close.
    async fn wait_for_close(&self) -> Result<(), String>;
}

/// Registered resource cleanup; `can_request` is false after forced closure.
pub type CleanupCallback = Box<
    dyn FnMut(bool) -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), NativeError>>
        + Send,
>;

struct ActiveRequest {
    kind: ActiveKind,
    id: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveKind {
    Request,
    Cleanup,
}

/// Wire reply validation: strict `{id, result}` or `{id, error: {code, message}}`,
/// plus interleaved screenshot diagnostics `{type: 'diagnostic', requestId, stage,
/// elapsedMs, errorCode?}`.
enum WireFrame {
    Result(Value),
    Error {
        code: String,
        message: String,
    },
    Diagnostic {
        request_id: String,
        stage: String,
        elapsed_ms: f64,
        error_code: Option<String>,
    },
}

fn parse_wire_frame(line: &str) -> Result<(String, WireFrame), String> {
    let value: Value = dsh_prelude::serde_json::from_str(line).map_err(|e| e.to_string())?;
    let object = value.as_object().ok_or("reply is not an object")?;
    if object.get("type").and_then(Value::as_str) == Some("diagnostic") {
        let request_id = object
            .get("requestId")
            .and_then(Value::as_str)
            .ok_or("diagnostic missing requestId")?
            .to_owned();
        let stage = object
            .get("stage")
            .and_then(Value::as_str)
            .ok_or("diagnostic missing stage")?
            .to_owned();
        let elapsed_ms = object
            .get("elapsedMs")
            .and_then(Value::as_f64)
            .filter(|v| *v >= 0.0)
            .ok_or("diagnostic missing nonnegative elapsedMs")?;
        let error_code = match object.get("errorCode") {
            None => None,
            Some(Value::String(code)) => Some(code.clone()),
            _ => return Err("diagnostic errorCode must be a string".into()),
        };
        return Ok((
            request_id.clone(),
            WireFrame::Diagnostic {
                request_id,
                stage,
                elapsed_ms,
                error_code,
            },
        ));
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or("reply missing id")?
        .to_owned();
    if let Some(error) = object.get("error") {
        let error_object = error.as_object().ok_or("error is not an object")?;
        let code = error_object
            .get("code")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .ok_or("error missing nonempty code")?
            .to_owned();
        let message = error_object
            .get("message")
            .and_then(Value::as_str)
            .ok_or("error missing message")?
            .to_owned();
        return Ok((id, WireFrame::Error { code, message }));
    }
    if object.contains_key("result") {
        return Ok((id.clone(), WireFrame::Result(object["result"].clone())));
    }
    Err("reply has neither result nor error".into())
}

fn diagnostic_line(
    request_id: &str,
    stage: &str,
    elapsed_ms: f64,
    error_code: Option<&str>,
) -> String {
    let mut record = dsh_prelude::serde_json::Map::new();
    record.insert("requestId".into(), Value::String(request_id.into()));
    record.insert("stage".into(), Value::String(stage.into()));
    record.insert(
        "elapsedMs".into(),
        dsh_prelude::serde_json::Number::from_f64(elapsed_ms)
            .map(Value::Number)
            .unwrap_or(Value::from(0)),
    );
    if let Some(code) = error_code {
        record.insert("errorCode".into(), Value::String(code.into()));
    }
    format!("{}{}", SCREENSHOT_PREFIX, Value::Object(record))
}

/// One Agent owns this connection and its native handles; other Agents use
/// independent connections.
pub struct NativeClient<C: NativeChannel> {
    handle: C,
    config: NativeClientConfig,
    chunks: Vec<u8>,
    failure: Option<NativeError>,
    disposal_started: bool,
    cleanups: Vec<CleanupCallback>,
    diagnostics: VecDeque<String>,
    diagnostic_bytes: usize,
    discarded_diagnostics: bool,
    report_diagnostic: Option<Box<dyn FnMut(&str) + Send>>,
}

impl<C: NativeChannel> NativeClient<C> {
    /// @param report_diagnostic Optional host diagnostic sink; never receives captured content.
    pub fn new(
        handle: C,
        config: NativeClientConfig,
        report_diagnostic: Option<Box<dyn FnMut(&str) + Send>>,
    ) -> Self {
        Self {
            handle,
            config,
            chunks: Vec::new(),
            failure: None,
            disposal_started: false,
            cleanups: Vec::new(),
            diagnostics: VecDeque::new(),
            diagnostic_bytes: 0,
            discarded_diagnostics: false,
            report_diagnostic,
        }
    }

    /// Whether this connection rejects new operations because it failed or is closing.
    pub fn disposed(&self) -> bool {
        self.failure.is_some() || self.disposal_started
    }

    /// Register resource cleanup before graceful connection closure.
    pub fn register_cleanup(&mut self, cleanup: CleanupCallback) -> Result<(), NativeError> {
        if self.disposed() {
            return Err(NativeError::with_cause_opt(
                "NATIVE_CLOSED",
                "Cannot register cleanup on a closing helper",
                self.failure.clone(),
            ));
        }
        self.cleanups.push(cleanup);
        Ok(())
    }

    /// Invalidate this Agent's handles and close its connection.
    pub fn invalidate(&mut self) {
        self.fail(NativeError::new("NATIVE_DISPOSED", "Helper disposed"));
    }

    fn fail(&mut self, error: NativeError) {
        if self.failure.is_some() {
            return;
        }
        self.failure = Some(error);
        self.chunks.clear();
        self.handle.close();
    }

    fn throw_if_failed(&self) -> Result<(), NativeError> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        Ok(())
    }

    fn diagnostic(&mut self, message: String) {
        if let Some(sink) = &mut self.report_diagnostic {
            // Diagnostic consumers must not replace the native result or prevent cleanup.
            let _guard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                sink(&message);
            }));
        }
    }

    fn retain_diagnostic(
        &mut self,
        request_id: &str,
        stage: &str,
        elapsed_ms: f64,
        error_code: Option<&str>,
        active_id: &str,
    ) {
        if request_id != active_id {
            return;
        }
        let line = diagnostic_line(request_id, stage, elapsed_ms, error_code);
        self.diagnostic_bytes += line.len();
        self.diagnostics.push_back(line);
        while self.diagnostic_bytes > DIAGNOSTIC_BUDGET_BYTES {
            if let Some(discarded) = self.diagnostics.pop_front() {
                self.diagnostic_bytes -= discarded.len();
                self.discarded_diagnostics = true;
            } else {
                break;
            }
        }
    }

    fn screenshot_diagnostics(&self) -> String {
        let mut lines: Vec<String> = self.diagnostics.iter().cloned().collect();
        if self.discarded_diagnostics {
            lines.insert(0, DISCARDED_MARKER.into());
        }
        lines.join("\n")
    }

    /// Send one operation. Native refusals preserve this connection; transport
    /// failures invalidate its handles.
    /// `cancel` is a future completing when the caller's abort signal fires.
    pub async fn request(
        &mut self,
        method: &str,
        params: Value,
        cancel: impl std::future::Future<Output = ()> + Send,
    ) -> Result<Value, NativeError> {
        if self.disposed() {
            let mut error = NativeError::new(
                "NATIVE_CLOSED",
                "Helper is closed; acquire fresh application handles",
            );
            error.cause = self.failure.clone().map(Box::new);
            return Err(error);
        }
        self.send(ActiveKind::Request, method, params, cancel).await
    }

    /// Dispatch cleanup after any active request acknowledges completion.
    pub async fn request_cleanup(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, NativeError> {
        match self
            .send(ActiveKind::Cleanup, method, params, std::future::pending())
            .await
        {
            Ok(value) => Ok(value),
            Err(error) => {
                self.fail(NativeError::with_cause(
                    "NATIVE_CLEANUP",
                    "Native resource cleanup failed; acquire fresh application handles",
                    error.clone(),
                ));
                let close_result = self.handle.wait_for_close().await;
                if let Err(close) = close_result {
                    return Err(NativeError::with_cause(
                        "NATIVE_CLEANUP",
                        "Native resource cleanup failed; acquire fresh application handles",
                        NativeError::new("CLEANUP_CLOSE", close),
                    ));
                }
                Err(error)
            }
        }
    }

    /// Stop new operations, settle registered resources, and close the connection.
    pub async fn dispose(&mut self) -> Result<(), Vec<NativeError>> {
        if self.disposal_started {
            return Ok(());
        }
        self.disposal_started = true;
        let mut errors = Vec::new();
        let can_request = self.failure.is_none();
        let mut cleanups = std::mem::take(&mut self.cleanups);
        for cleanup in cleanups.iter_mut() {
            if let Err(error) = cleanup(can_request).await {
                errors.push(error);
            }
        }
        self.invalidate();
        if let Err(close) = self.handle.wait_for_close().await {
            errors.push(NativeError::new("NATIVE_CLOSE", close));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    async fn write_frame(
        &mut self,
        frame: &str,
        write_error: &'static str,
    ) -> Result<(), NativeError> {
        match self.handle.write(frame.as_bytes()).await {
            Ok(()) => Ok(()),
            Err(_text) => {
                let error = NativeError::new("NATIVE_IO", write_error);
                self.fail(error.clone());
                Err(error)
            }
        }
    }

    async fn send(
        &mut self,
        kind: ActiveKind,
        method: &str,
        params: Value,
        cancel: impl std::future::Future<Output = ()> + Send,
    ) -> Result<Value, NativeError> {
        self.throw_if_failed()?;
        let id = dsh_prelude::uuid::Uuid::new_v4().to_string();
        let capture = method == "screenshot";
        self.diagnostics.clear();
        self.diagnostic_bytes = 0;
        self.discarded_diagnostics = false;
        let started = Instant::now();
        let frame = format!(
            "{}\n",
            json!({ "id": id, "method": method, "params": params })
        );
        if frame.len() > self.config.max_request_bytes {
            let error = NativeError::new(
                "NATIVE_REQUEST_LIMIT",
                "Request exceeded the configured byte limit before dispatch",
            );
            if kind == ActiveKind::Cleanup {
                self.fail(error.clone());
            }
            return Err(error);
        }
        self.write_frame(&frame, "Writing a helper request failed")
            .await?;
        if capture {
            self.diagnostic(diagnostic_line(&id, "host.dispatch", 0.0, None));
        }
        let timeout_ms = if capture {
            self.config
                .timeout_ms
                .min(self.config.screenshot_timeout_ms)
        } else {
            self.config.timeout_ms
        };
        let deadline = tokio::time::sleep(Duration::from_millis(timeout_ms));
        tokio::pin!(deadline);
        tokio::pin!(cancel);
        let active = ActiveRequest {
            kind,
            id: id.clone(),
        };
        let mut grace_deadline: Option<std::pin::Pin<Box<tokio::time::Sleep>>> = None;

        enum Drive {
            Result(Value),
            Interrupted(NativeError),
        }

        let mut interruption: Option<NativeError> = None;
        let drive: Drive = 'drive: loop {
            enum Event {
                Chunk(Option<Vec<u8>>),
                Timeout,
                Cancelled,
                Done(Result<(), String>),
            }
            let event = if interruption.is_some() {
                // After cancellation the helper gets one graceMs window, started at the
                // interrupt, to acknowledge the cancel frame.
                if grace_deadline.is_none() {
                    grace_deadline = Some(Box::pin(tokio::time::sleep(Duration::from_millis(
                        self.config.grace_ms,
                    ))));
                }
                let grace = grace_deadline.as_mut().unwrap();
                tokio::select! {
                    chunk = self.handle.recv() => Event::Chunk(chunk),
                    _ = grace.as_mut() => {
                        let cause = interruption.clone().unwrap_or_else(|| NativeError::new("NATIVE_CANCELLED", "cancelled"));
                        let error = NativeError::with_cause(
                            "NATIVE_CLEANUP",
                            "Native operation did not acknowledge cancellation; acquire fresh application handles",
                            cause,
                        );
                        self.fail(error.clone());
                        break 'drive Drive::Interrupted(error);
                    }
                }
            } else {
                tokio::select! {
                    chunk = self.handle.recv() => Event::Chunk(chunk),
                    _ = &mut deadline => Event::Timeout,
                    _ = &mut cancel => Event::Cancelled,
                    done = self.handle.done() => Event::Done(done),
                }
            };
            match event {
                Event::Done(Ok(())) => {
                    let error = NativeError::new(
                        "NATIVE_EXITED",
                        "Native connection closed; acquire fresh application handles",
                    );
                    self.fail(error.clone());
                    break 'drive Drive::Interrupted(error);
                }
                Event::Done(Err(_text)) => {
                    let error = NativeError::new("NATIVE_EXITED", "Native connection failed");
                    self.fail(error.clone());
                    break 'drive Drive::Interrupted(error);
                }
                Event::Chunk(None) => {
                    let error = NativeError::new(
                        "NATIVE_EOF",
                        "Native connection ended; acquire fresh application handles",
                    );
                    self.fail(error.clone());
                    break 'drive Drive::Interrupted(error);
                }
                Event::Timeout => {
                    let error = NativeError::new(
                        "NATIVE_TIMEOUT",
                        format!("Operation exceeded {timeout_ms}ms"),
                    );
                    interruption = Some(error);
                    let cancel_frame = format!("{}\n", json!({ "type": "cancel", "id": id }));
                    if let Err(error) = self
                        .write_frame(&cancel_frame, "Sending native cancellation failed")
                        .await
                    {
                        break 'drive Drive::Interrupted(error);
                    }
                }
                Event::Cancelled => {
                    let error = NativeError::new(
                        "NATIVE_CANCELLED",
                        "Operation cancelled; inspect fresh state before retrying input",
                    );
                    interruption = Some(error);
                    let cancel_frame = format!("{}\n", json!({ "type": "cancel", "id": id }));
                    if let Err(error) = self
                        .write_frame(&cancel_frame, "Sending native cancellation failed")
                        .await
                    {
                        break 'drive Drive::Interrupted(error);
                    }
                }
                Event::Chunk(Some(chunk)) => {
                    if self.chunks.len() + chunk.len() > self.config.max_response_bytes {
                        let error = NativeError::new(
                            "NATIVE_RESPONSE_LIMIT",
                            "Helper response exceeded the configured byte limit",
                        );
                        self.fail(error.clone());
                        break 'drive Drive::Interrupted(error);
                    }
                    self.chunks.extend_from_slice(&chunk);
                    loop {
                        let Some(newline) = self.chunks.iter().position(|byte| *byte == b'\n')
                        else {
                            break;
                        };
                        let line_bytes: Vec<u8> = self.chunks.drain(..newline).collect();
                        self.chunks.remove(0);
                        let Ok(line) = String::from_utf8(line_bytes) else {
                            let error = NativeError::new(
                                "NATIVE_PROTOCOL",
                                "Helper returned an invalid response; acquire fresh application handles",
                            );
                            self.fail(error.clone());
                            return Err(error);
                        };
                        match parse_wire_frame(&line) {
                            Ok((
                                _,
                                WireFrame::Diagnostic {
                                    request_id,
                                    stage,
                                    elapsed_ms,
                                    error_code,
                                },
                            )) => {
                                self.retain_diagnostic(
                                    &request_id,
                                    &stage,
                                    elapsed_ms,
                                    error_code.as_deref(),
                                    &active.id,
                                );
                            }
                            Ok((reply_id, frame)) if reply_id == active.id => match frame {
                                WireFrame::Result(result) => {
                                    if let Some(interrupted) = interruption.clone() {
                                        break 'drive Drive::Interrupted(interrupted);
                                    }
                                    if capture {
                                        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                                        self.diagnostic(diagnostic_line(
                                            &id,
                                            "host.reply",
                                            elapsed,
                                            None,
                                        ));
                                    }
                                    break 'drive Drive::Result(result);
                                }
                                WireFrame::Error { code, message } => {
                                    let error = NativeError::new(code.clone(), message);
                                    if active.kind == ActiveKind::Cleanup
                                        || code == "NATIVE_RESPONSE_LIMIT"
                                    {
                                        self.fail(error.clone());
                                    }
                                    break 'drive Drive::Interrupted(error);
                                }
                                _ => {}
                            },
                            Ok(_) => {
                                // Helper reply has no matching request.
                                let error = NativeError::new(
                                    "NATIVE_PROTOCOL",
                                    "Helper returned an invalid response; acquire fresh application handles",
                                );
                                self.fail(error.clone());
                                return Err(error);
                            }
                            Err(_) => {
                                let error = NativeError::new(
                                    "NATIVE_PROTOCOL",
                                    "Helper returned an invalid response; acquire fresh application handles",
                                );
                                self.fail(error.clone());
                                return Err(error);
                            }
                        }
                    }
                    if self.failure.is_some() {
                        let error = self.failure.clone().unwrap();
                        break 'drive Drive::Interrupted(error);
                    }
                }
            }
            if matches!(active.kind, ActiveKind::Cleanup) && self.failure.is_some() {
                let error = self.failure.clone().unwrap();
                break 'drive Drive::Interrupted(error);
            }
        };

        let mut outcome = match drive {
            Drive::Result(value) => {
                if let Some(interrupted) = interruption {
                    Err(interrupted)
                } else {
                    self.throw_if_failed().map(|_| value)
                }
            }
            Drive::Interrupted(error) => Err(error),
        };
        if capture {
            let diagnostics = self.screenshot_diagnostics();
            if let Err(error) = &mut outcome {
                if !diagnostics.is_empty() {
                    error.message = format!(
                        "{}\nScreenshot diagnostics:\n{}",
                        error.message, diagnostics
                    );
                }
            }
            if !diagnostics.is_empty() {
                self.diagnostic(diagnostics);
            }
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            self.diagnostic(diagnostic_line(&id, "host.settled", elapsed, None));
        }
        outcome
    }
}

impl NativeError {
    fn with_cause_opt(code: &str, message: &str, cause: Option<NativeError>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            cause: cause.map(Box::new),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    struct TestChannel {
        incoming: Mutex<VecDeque<Vec<u8>>>,
        written: Arc<Mutex<Vec<String>>>,
        closed: Mutex<bool>,
    }

    #[async_trait]
    impl NativeChannel for TestChannel {
        async fn write(&self, data: &[u8]) -> Result<(), String> {
            self.written
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(data).to_string());
            Ok(())
        }
        async fn recv(&self) -> Option<Vec<u8>> {
            let chunk = self.incoming.lock().unwrap().pop_front();
            match chunk {
                Some(chunk) => Some(chunk),
                None => std::future::pending().await,
            }
        }
        async fn done(&self) -> Result<(), String> {
            std::future::pending().await
        }
        fn close(&self) {
            *self.closed.lock().unwrap() = true;
        }
        async fn wait_for_close(&self) -> Result<(), String> {
            Ok(())
        }
    }

    fn config() -> NativeClientConfig {
        NativeClientConfig {
            helper_path: "/helper".into(),
            cwd: "/".into(),
            timeout_ms: 50,
            connect_timeout_ms: 50,
            screenshot_timeout_ms: 20,
            ax_timeout_ms: 30,
            max_request_bytes: 1024,
            max_response_bytes: 4096,
            grace_ms: 20,
            text_event_interval_ms: 0.25,
            max_click_hold_ms: 5000,
        }
    }

    #[tokio::test]
    async fn request_limit_rejects_oversize_frames() {
        let channel = TestChannel {
            incoming: Mutex::new(VecDeque::new()),
            written: Arc::new(Mutex::new(Vec::new())),
            closed: Mutex::new(false),
        };
        let mut client = NativeClient::new(channel, config(), None);
        let big = json!({"pad": "x".repeat(4096)});
        let error = client
            .request("listApps", big, std::future::pending())
            .await
            .unwrap_err();
        assert_eq!(error.code, "NATIVE_REQUEST_LIMIT");
    }

    #[tokio::test]
    async fn wire_reply_validation_rejects_unknown_ids() {
        let mut incoming: VecDeque<Vec<u8>> = VecDeque::new();
        incoming.push_back(b"{\"id\":\"other\",\"result\":{}}\n".to_vec());
        let channel = TestChannel {
            incoming: Mutex::new(incoming),
            written: Arc::new(Mutex::new(Vec::new())),
            closed: Mutex::new(false),
        };
        let mut client = NativeClient::new(channel, config(), None);
        let error = client
            .request("listApps", json!({}), std::future::pending())
            .await
            .unwrap_err();
        assert_eq!(error.code, "NATIVE_PROTOCOL");
        assert!(client.disposed());
    }

    #[tokio::test]
    async fn parses_result_frame_for_active_request() {
        let written = Arc::new(Mutex::new(Vec::new()));
        // Reply id must match the generated request id; deliver a frame whose id is
        // patched at write time — emulate by reading what was written.
        let writer = written.clone();
        struct ReactiveChannel {
            incoming: Mutex<VecDeque<Vec<u8>>>,
            written: Arc<Mutex<Vec<String>>>,
        }
        #[async_trait]
        impl NativeChannel for ReactiveChannel {
            async fn write(&self, data: &[u8]) -> Result<(), String> {
                let text = String::from_utf8_lossy(data).to_string();
                self.written.lock().unwrap().push(text.clone());
                if text.contains("\"method\":\"listApps\"") {
                    let frame: Value = dsh_prelude::serde_json::from_str(text.trim()).unwrap();
                    let id = frame["id"].as_str().unwrap().to_owned();
                    self.incoming.lock().unwrap().push_back(
                        format!("{{\"id\":\"{id}\",\"result\":{{\"ok\":true}}}}\n").into_bytes(),
                    );
                }
                Ok(())
            }
            async fn recv(&self) -> Option<Vec<u8>> {
                let chunk = self.incoming.lock().unwrap().pop_front();
                match chunk {
                    Some(chunk) => Some(chunk),
                    None => std::future::pending().await,
                }
            }
            async fn done(&self) -> Result<(), String> {
                std::future::pending().await
            }
            fn close(&self) {}
            async fn wait_for_close(&self) -> Result<(), String> {
                Ok(())
            }
        }
        let channel = ReactiveChannel {
            incoming: Mutex::new(VecDeque::new()),
            written: writer,
        };
        let mut client = NativeClient::new(channel, config(), None);
        let result = client
            .request("listApps", json!({}), std::future::pending())
            .await
            .unwrap();
        assert_eq!(result, json!({"ok": true}));
        assert!(!client.disposed());
    }

    #[test]
    fn diagnostic_budget_discards_oldest() {
        let channel = TestChannel {
            incoming: Mutex::new(VecDeque::new()),
            written: Arc::new(Mutex::new(Vec::new())),
            closed: Mutex::new(false),
        };
        let mut client = NativeClient::new(channel, config(), None);
        for index in 0..200 {
            client.retain_diagnostic("req", &format!("stage{index}"), 1.0, None, "req");
        }
        assert!(client.discarded_diagnostics);
        assert!(client.diagnostic_bytes <= 8192 + 200);
        let text = client.screenshot_diagnostics();
        assert!(text.starts_with("[Earlier screenshot diagnostic records were discarded"));
    }
}
