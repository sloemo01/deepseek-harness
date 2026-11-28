//! Upload answer stream validation and the native archive transport.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use dsh_prelude::bytes::Bytes;
use dsh_prelude::futures::StreamExt;
use dsh_prelude::serde::{Deserialize, Serialize};

use super::wire::{DeepseekChatImportLine, DeepseekChatImportResponse, UPLOAD_ROUTE, parse_line};

pub const INVALID_ANSWER: &str = "the server answered with invalid JSON";
pub const MISSING_RESULT: &str = "the server ended the answer without a result";
pub const CANCELLED: &str = "the upload was cancelled";
pub const CONNECTION_FAILED: &str = "the upload connection failed";

/// Progress of one upload: bytes still sending, the Host reading the archive, then Sessions written.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum UploadProgress {
    Uploading { fraction: f64 },
    Reading,
    Importing { done: f64, total: f64 },
}

/// The Host outcome, or a transport failure before an outcome line arrived.
#[derive(Clone, Debug, PartialEq)]
pub enum UploadAnswer {
    Response(DeepseekChatImportResponse),
    Transport(String),
}

impl UploadAnswer {
    pub fn transport(message: impl Into<String>) -> Self {
        Self::Transport(message.into())
    }
}

/// One decoded answer step: streamed progress, the outcome, or a line that is not valid protocol JSON.
#[derive(Clone, Debug, PartialEq)]
pub enum AnswerStep {
    Progress { done: f64, total: f64 },
    Outcome { outcome: DeepseekChatImportResponse },
    Invalid,
}

/// Incremental reader over the cumulative answer text. Only newline-terminated
/// lines are protocol input; a trailing partial line never becomes a line at EOF.
#[derive(Clone, Debug, Default)]
pub struct AnswerReader {
    parsed: usize,
}

impl AnswerReader {
    /// Fold the whole answer text received so far into the newly completed lines.
    pub fn take(&mut self, text: &str) -> Vec<AnswerStep> {
        let mut steps = Vec::new();
        let bytes = text.as_bytes();
        while self.parsed <= bytes.len() {
            let Some(relative_end) = bytes[self.parsed..].iter().position(|byte| *byte == b'\n')
            else {
                break;
            };
            let end = self.parsed + relative_end;
            let line = &text[self.parsed..end];
            self.parsed = end + 1;
            match parse_line(line) {
                None => steps.push(AnswerStep::Invalid),
                Some(DeepseekChatImportLine::Progress { done, total }) => {
                    steps.push(AnswerStep::Progress { done, total })
                }
                Some(DeepseekChatImportLine::Outcome { outcome }) => {
                    steps.push(AnswerStep::Outcome { outcome })
                }
            }
        }
        steps
    }
}

/// Accumulates one answer that arrives in pieces, and reports its single outcome.
/// The first invalid line settles the answer; later lines and outcomes cannot replace it.
pub struct AnswerCollector<F> {
    reader: AnswerReader,
    outcome: Option<DeepseekChatImportResponse>,
    invalid: bool,
    on_progress: F,
}

impl<F> AnswerCollector<F>
where
    F: FnMut(UploadProgress),
{
    pub fn new(on_progress: F) -> Self {
        Self {
            reader: AnswerReader::default(),
            outcome: None,
            invalid: false,
            on_progress,
        }
    }

    /// Fold the whole answer text received so far. Returns true once an invalid line settles it.
    pub fn take(&mut self, text: &str) -> bool {
        for step in self.reader.take(text) {
            match step {
                AnswerStep::Invalid => {
                    self.invalid = true;
                    return true;
                }
                AnswerStep::Progress { done, total } => {
                    (self.on_progress)(UploadProgress::Importing { done, total })
                }
                AnswerStep::Outcome { outcome } => self.outcome = Some(outcome),
            }
        }
        false
    }

    /// The Host outcome, or why the answer never carried one.
    pub fn finish(&self) -> UploadAnswer {
        if self.invalid {
            return UploadAnswer::transport(INVALID_ANSWER);
        }
        if let Some(outcome) = &self.outcome {
            return UploadAnswer::Response(outcome.clone());
        }
        UploadAnswer::transport(MISSING_RESULT)
    }
}

/// Incremental UTF-8 decoder matching `TextDecoderStream`'s stream-boundary behavior
/// closely enough for protocol text: incomplete sequences stay buffered and malformed
/// input becomes U+FFFD instead of panicking or discarding the stream.
#[derive(Default)]
struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    fn push(&mut self, bytes: &[u8]) -> String {
        if self.pending.is_empty() {
            if let Ok(text) = std::str::from_utf8(bytes) {
                return text.to_owned();
            }
        }
        let mut data = std::mem::take(&mut self.pending);
        data.extend_from_slice(bytes);
        let mut output = String::new();
        let mut offset = 0;
        while offset < data.len() {
            match std::str::from_utf8(&data[offset..]) {
                Ok(valid) => {
                    output.push_str(valid);
                    offset = data.len();
                }
                Err(error) => {
                    let valid_end = offset + error.valid_up_to();
                    if valid_end > offset {
                        output.push_str(
                            std::str::from_utf8(&data[offset..valid_end])
                                .expect("valid_up_to is a UTF-8 boundary"),
                        );
                    }
                    match error.error_len() {
                        Some(invalid_len) => {
                            output.push('\u{fffd}');
                            offset = valid_end + invalid_len;
                        }
                        None => {
                            self.pending = data[valid_end..].to_vec();
                            return output;
                        }
                    }
                }
            }
        }
        output
    }
}

/// Streaming NDJSON answer parser used by native transports. It preserves the
/// browser transport's important ordering rules: every complete line is decoded
/// as protocol JSON, invalid beats every outcome, and a trailing unterminated
/// fragment is ignored at EOF.
pub struct NdjsonAnswerParser {
    decoder: Utf8StreamDecoder,
    reader: AnswerReader,
    text: String,
    host_outcome: Option<DeepseekChatImportResponse>,
    invalid: bool,
    finished: Option<UploadAnswer>,
    /// Latest importing progress line.
    pub progress: Option<UploadProgress>,
    progress_revision: u64,
}

impl Default for NdjsonAnswerParser {
    fn default() -> Self {
        Self {
            decoder: Utf8StreamDecoder::default(),
            reader: AnswerReader::default(),
            text: String::new(),
            host_outcome: None,
            invalid: false,
            finished: None,
            progress: None,
            progress_revision: 0,
        }
    }
}

impl NdjsonAnswerParser {
    /// Push one arbitrary byte fragment from the answer body.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> bool {
        if self.invalid || self.finished.is_some() {
            return true;
        }
        let decoded = self.decoder.push(bytes);
        if decoded.is_empty() {
            return false;
        }
        self.text.push_str(&decoded);
        self.take_complete_lines()
    }

    /// Push one logical line for tests or a line-oriented transport adapter.
    /// Empty lines are invalid protocol input, exactly as in `JSON.parse`.
    pub fn push_line(&mut self, line: &str) -> bool {
        self.text.push_str(line);
        self.text.push('\n');
        self.take_complete_lines()
    }

    fn take_complete_lines(&mut self) -> bool {
        for step in self.reader.take(&self.text) {
            match step {
                AnswerStep::Invalid => {
                    self.invalid = true;
                    return true;
                }
                AnswerStep::Progress { done, total } => {
                    self.progress = Some(UploadProgress::Importing { done, total });
                    self.progress_revision += 1;
                }
                AnswerStep::Outcome { outcome } => self.host_outcome = Some(outcome),
            }
        }
        false
    }

    /// Finish at EOF. No outcome means the server ended early; the trailing
    /// unterminated bytes are not reparsed as a line.
    pub fn finish(&mut self) -> UploadAnswer {
        if let Some(finished) = &self.finished {
            return finished.clone();
        }
        let answer = if self.invalid {
            UploadAnswer::transport(INVALID_ANSWER)
        } else if let Some(outcome) = &self.host_outcome {
            UploadAnswer::Response(outcome.clone())
        } else {
            UploadAnswer::transport(MISSING_RESULT)
        };
        self.finished = Some(answer.clone());
        answer
    }

    /// Monotonic revision of the latest progress line, used by streaming callers
    /// to report each progress value exactly once.
    pub fn progress_revision(&self) -> u64 {
        self.progress_revision
    }

    /// The answer if already settled. Transports use `finish` at EOF; this is
    /// a read-only projection for UI state.
    pub fn outcome(&self) -> Option<UploadAnswer> {
        if self.invalid {
            Some(UploadAnswer::transport(INVALID_ANSWER))
        } else {
            self.host_outcome.clone().map(UploadAnswer::Response)
        }
    }
}

/// Cancellation handle shared by an upload caller and its controller.
#[derive(Clone, Debug, Default)]
pub struct UploadCancellation {
    inner: Arc<UploadCancellationInner>,
}

#[derive(Debug, Default)]
struct UploadCancellationInner {
    cancelled: AtomicBool,
    notify: tokio::sync::Notify,
}

impl UploadCancellation {
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    async fn wait(&self) {
        loop {
            let notified = self.inner.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

fn upload_url(base_url: &str, workspace_id: &str) -> Result<String, String> {
    let base = reqwest::Url::parse(base_url).map_err(|error| error.to_string())?;
    let mut url = base.join(UPLOAD_ROUTE).map_err(|error| error.to_string())?;
    url.query_pairs_mut()
        .append_pair("workspaceId", workspace_id);
    Ok(url.into())
}

/// Send one archive through the native streaming transport and follow the NDJSON
/// answer to its outcome. The byte-progress behavior mirrors the browser XHR
/// transport: upload fractions are emitted while bytes enter the request body,
/// the reading phase starts when the last byte is committed, cancellation drops
/// the in-flight request, and only a 200 body is decoded as NDJSON.
pub async fn upload_archive_bytes<F>(
    base_url: &str,
    archive: Arc<Vec<u8>>,
    workspace_id: &str,
    on_progress: F,
    cancellation: UploadCancellation,
) -> UploadAnswer
where
    F: Fn(UploadProgress) + Send + Sync + 'static,
{
    let url = match upload_url(base_url, workspace_id) {
        Ok(url) => url,
        Err(error) => return UploadAnswer::transport(error),
    };
    if cancellation.is_cancelled() {
        return UploadAnswer::transport(CANCELLED);
    }

    let total = archive.len();
    let progress = Arc::new(on_progress);
    if total == 0 {
        progress(UploadProgress::Reading);
    }
    let body_cancel = cancellation.clone();
    let body_progress = progress.clone();
    let stream = dsh_prelude::futures::stream::unfold(
        (archive, 0usize, body_progress, body_cancel),
        move |(bytes, offset, progress, cancel)| async move {
            if offset >= bytes.len() || cancel.is_cancelled() {
                return None;
            }
            let end = (offset + 64 * 1024).min(bytes.len());
            if total > 0 {
                progress(UploadProgress::Uploading {
                    fraction: end as f64 / total as f64,
                });
            }
            if end == bytes.len() {
                progress(UploadProgress::Reading);
            }
            let chunk = Bytes::copy_from_slice(&bytes[offset..end]);
            Some((
                Ok::<Bytes, std::io::Error>(chunk),
                (bytes, end, progress, cancel),
            ))
        },
    );

    let client = reqwest::Client::new();
    let request = client
        .post(url)
        .header("content-type", "application/octet-stream")
        .body(reqwest::Body::wrap_stream(stream))
        .send();
    tokio::pin!(request);
    let response = tokio::select! {
        () = cancellation.wait() => return UploadAnswer::transport(CANCELLED),
        response = &mut request => match response {
            Ok(response) => response,
            Err(error) => {
                if cancellation.is_cancelled() {
                    return UploadAnswer::transport(CANCELLED);
                }
                return UploadAnswer::transport(error.to_string());
            }
        },
    };

    if response.status() != reqwest::StatusCode::OK {
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        return UploadAnswer::transport(format!("HTTP {status}: {text}"));
    }

    let mut parser = NdjsonAnswerParser::default();
    let mut reported_progress_revision = 0;
    let body = response.bytes_stream();
    tokio::pin!(body);
    loop {
        let item = tokio::select! {
            () = cancellation.wait() => return UploadAnswer::transport(CANCELLED),
            item = body.next() => item,
        };
        let Some(item) = item else { break };
        match item {
            Ok(bytes) => {
                let invalid = parser.push_bytes(&bytes);
                if parser.progress_revision() != reported_progress_revision {
                    reported_progress_revision = parser.progress_revision();
                    if let Some(UploadProgress::Importing { done, total }) = parser.progress {
                        progress(UploadProgress::Importing { done, total });
                    }
                }
                if invalid {
                    return parser.finish();
                }
            }
            Err(error) => {
                if cancellation.is_cancelled() {
                    return UploadAnswer::transport(CANCELLED);
                }
                return UploadAnswer::transport(error.to_string());
            }
        }
    }
    parser.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn reader_ignores_unterminated_final_line() {
        let mut reader = AnswerReader::default();
        assert!(
            reader
                .take(r#"{"type":"progress","done":1,"total":2}"#)
                .is_empty()
        );
        assert_eq!(
            reader.take(
                r#"{"type":"progress","done":1,"total":2}
"#
            ),
            vec![AnswerStep::Progress {
                done: 1.0,
                total: 2.0
            }]
        );
    }

    #[test]
    fn invalid_line_beats_an_outcome_in_the_same_chunk() {
        let mut progress = Vec::new();
        let mut collector = AnswerCollector::new(|next| progress.push(next));
        let text = format!(
            "{}\nnot json\n",
            json!({"type":"outcome","outcome":{"ok":false,"error":{"reason":"busy","message":"busy"}}})
        );
        assert!(collector.take(&text));
        assert_eq!(collector.finish(), UploadAnswer::transport(INVALID_ANSWER));
    }

    #[test]
    fn parser_handles_split_progress_and_outcome() {
        let mut parser = NdjsonAnswerParser::default();
        parser.push_bytes(br#"{"type":"progress","done":1"#);
        parser.push_bytes(
            br#", "total":2}
{"type":"outcome","outcome":{"ok":false,"error":{"reason":"busy","message":"bad"}}}
"#,
        );
        assert_eq!(
            parser.progress,
            Some(UploadProgress::Importing {
                done: 1.0,
                total: 2.0
            })
        );
        assert!(matches!(
            parser.finish(),
            UploadAnswer::Response(DeepseekChatImportResponse::Err { .. })
        ));
    }

    #[test]
    fn eof_without_result_is_missing_result() {
        let mut parser = NdjsonAnswerParser::default();
        parser.push_line(r#"{"type":"progress","done":1,"total":2}"#);
        assert_eq!(parser.finish(), UploadAnswer::transport(MISSING_RESULT));
    }

    #[test]
    fn blank_line_is_invalid_protocol_json() {
        let mut parser = NdjsonAnswerParser::default();
        assert!(parser.push_line(""));
        assert_eq!(parser.finish(), UploadAnswer::transport(INVALID_ANSWER));
    }

    #[test]
    fn split_utf8_is_buffered() {
        let text = "é";
        let mut parser = NdjsonAnswerParser::default();
        parser.push_bytes(&text.as_bytes()[..1]);
        parser.push_bytes(&text.as_bytes()[1..]);
        assert!(!parser.invalid);
    }

    #[test]
    fn query_uses_url_search_params_encoding() {
        assert_eq!(
            upload_url("https://example.test/base/", "space id/⧉").unwrap(),
            "https://example.test/base/api/deepseek-chat-import/archive?workspaceId=space+id%2F%E2%A7%89"
        );
    }
}
