//! Model-facing `job_output`, `job_list`, and `job_kill` tools over
//! `ctx.jobs`, plus completion-notice delivery.
//!
//! Rust port of `packages/jobs/tool-jobs/src/index.ts` and `render.ts`.
//!
//! Cross-lane facades: the integration layer registers the three tools and
//! wires the settlement listener; this unit owns the exact model-facing
//! rendering — the consuming delta, the status line, the public projection,
//! notice fitting, and bounded-wait validation.

pub mod render {
    /// Job chunk mirrored from the registry seam.
    #[derive(Debug, Clone, PartialEq)]
    pub struct ToolJobChunk {
        pub at: u64,
        pub text: String,
        pub channel: Option<String>,
        pub gap_before: bool,
    }

    /// Job state safe for model-authored programs; ownership and offsets are
    /// omitted.
    #[derive(Debug, Clone, PartialEq, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct PublicJobSnapshot {
        pub id: String,
        pub kind: String,
        pub label: String,
        pub status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub detail: Option<String>,
        pub started_at: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub finished_at: Option<f64>,
    }

    /// The one-line qualifier the model reads beside a status: live progress
    /// while the job runs, the terminal reason once it settled.
    pub fn job_detail(progress: Option<&str>, detail: Option<&str>) -> Option<String> {
        progress.or(detail).map(str::to_string)
    }

    /// Render generic status with optional detail.
    pub fn status_line(status: &str, detail: Option<&str>) -> String {
        match detail {
            Some(detail) => format!("[status: {status}, {detail}]"),
            None => format!("[status: {status}]"),
        }
    }

    /// Render one consuming read for the model: stdout and unlabeled chunks
    /// in order, then every stderr chunk in one `[stderr]` section, exactly
    /// as the shell tools render a foreground result. `log` chunks are
    /// producer narration for observers and never reach the model. Lost
    /// bytes end the read with the dropped-output notice, naming the spill
    /// files the job's sources keep.
    pub fn render_model_delta(
        chunks: &[ToolJobChunk],
        lossy: bool,
        spill_paths: &[String],
    ) -> String {
        let visible: Vec<&ToolJobChunk> = chunks
            .iter()
            .filter(|chunk| chunk.channel.as_deref() != Some("log"))
            .collect();
        let out: String = visible
            .iter()
            .filter(|chunk| chunk.channel.as_deref() != Some("stderr"))
            .map(|chunk| chunk.text.as_str())
            .collect();
        let err: String = visible
            .iter()
            .filter(|chunk| chunk.channel.as_deref() == Some("stderr"))
            .map(|chunk| chunk.text.as_str())
            .collect();
        let separator = if !out.is_empty() && !out.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let body = if err.is_empty() {
            out
        } else {
            format!("{out}{separator}[stderr]\n{err}")
        };
        let gapped = visible.iter().any(|chunk| chunk.gap_before);
        if !lossy && !gapped {
            return body;
        }
        let files = if spill_paths.is_empty() {
            "(unavailable)".to_string()
        } else {
            spill_paths.join(", ")
        };
        let notice = format!("[some output was dropped from memory; full output: {files}]");
        let separator = if !body.is_empty() && !body.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        format!("{body}{separator}{notice}")
    }
}

pub use render::{PublicJobSnapshot, ToolJobChunk, job_detail, render_model_delta, status_line};

/// Cordis plugin identity.
pub const NAME: &str = "tool-jobs";

/// How an uncollected completion reaches an owner that is already idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompletionDelivery {
    Quiet,
    #[default]
    Wakeup,
}

/// Configures bounded `job_output` waits and completion-notice delivery.
#[derive(Debug, Clone)]
pub struct ToolJobsConfig {
    pub wait_timeout_ms: u64,
    pub max_wait_timeout_ms: u64,
    pub completion_delivery: CompletionDelivery,
    pub max_consecutive_wakes: Option<u64>,
    pub inline_output_bytes: u64,
}

impl Default for ToolJobsConfig {
    fn default() -> Self {
        Self {
            wait_timeout_ms: 30_000,
            max_wait_timeout_ms: 600_000,
            completion_delivery: CompletionDelivery::Wakeup,
            max_consecutive_wakes: None,
            inline_output_bytes: 2048,
        }
    }
}

impl ToolJobsConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.wait_timeout_ms < 1 {
            return Err("waitTimeoutMs must be a positive number".to_string());
        }
        if self.max_wait_timeout_ms < 1 {
            return Err("maxWaitTimeoutMs must be a positive number".to_string());
        }
        if self.max_consecutive_wakes.is_some_and(|wakes| wakes < 1) {
            return Err("maxConsecutiveWakes must be a positive number".to_string());
        }
        Ok(())
    }
}

/// UTF-8-safe tail retention.
pub fn retain_tail(text: &str, max_bytes: u64) -> String {
    let raw = text.as_bytes();
    if raw.len() as u64 <= max_bytes {
        return text.to_string();
    }
    let mut start = raw.len().saturating_sub(max_bytes as usize);
    while start < raw.len() && (raw[start] & 0xC0) == 0x80 {
        start += 1;
    }
    String::from_utf8_lossy(&raw[start..]).to_string()
}

/// UTF-8-safe head retention.
pub fn retain_head(text: &str, max_bytes: u64) -> String {
    let raw = text.as_bytes();
    if raw.len() as u64 <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes as usize;
    while end > 0 && end < raw.len() && (raw[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    String::from_utf8_lossy(&raw[..end]).to_string()
}

/// Fit `content + suffix` into `max_bytes`, marking truncation.
pub fn fit_with_suffix(
    content: &str,
    suffix: &str,
    max_bytes: Option<u64>,
    omitted: &str,
) -> String {
    let complete = format!("{content}{suffix}");
    let Some(max_bytes) = max_bytes else {
        return complete;
    };
    if complete.len() as u64 <= max_bytes {
        return complete;
    }
    let fixed = format!(
        "{}{suffix}",
        if content.ends_with(omitted.trim_start()) {
            ""
        } else {
            omitted
        }
    );
    let fixed_bytes = fixed.len() as u64;
    if fixed_bytes >= max_bytes {
        return retain_tail(&fixed, max_bytes);
    }
    format!("{}{fixed}", retain_tail(content, max_bytes - fixed_bytes))
}

/// Bound a context summary line (mirrors `boundContextSummary`: single line,
/// bounded length).
pub fn bound_context_summary(text: &str) -> String {
    const LIMIT: usize = 80;
    let single = text.replace('\n', " ");
    if single.len() <= LIMIT {
        single
    } else {
        format!("{}…", &single[..LIMIT - 1])
    }
}

/// One-line account of a settled job for the notice's collapsed row.
pub fn completion_summary(kind: &str, label: &str, status: &str, detail: Option<&str>) -> String {
    bound_context_summary(&format!("{kind} {label} {}", status_line(status, detail)))
}

/// The job's label as a notice names it: the first non-empty line, bounded.
pub fn notice_detail(kind: &str, label: &str, status: &str, detail: Option<&str>) -> String {
    let text = label.trim_start();
    let first_line = match text.find('\n') {
        None => text.to_string(),
        Some(newline) => format!("{}…", &text[..newline]),
    };
    let bounded = bound_context_summary(&first_line);
    format!(
        " ({kind}: {bounded}) finished {}",
        status_line(status, detail)
    )
}

/// The notice that carries the job's output and final result, when the
/// complete text fits both `max_bytes` and the producer's cap.
pub fn inline_completion_notice(
    job_id: &str,
    kind: &str,
    label: &str,
    status: &str,
    detail: Option<&str>,
    output: &str,
    max_bytes: u64,
    output_limit_bytes: Option<u64>,
) -> Option<String> {
    let head = format!(
        "background job {job_id}{}",
        notice_detail(kind, label, status, detail)
    );
    let text = if output.is_empty() {
        format!("{head}. No new output.")
    } else {
        format!(
            "{head}. Output:\n{}",
            output.strip_suffix('\n').unwrap_or(output)
        )
    };
    let bytes = text.len() as u64;
    if bytes <= max_bytes && bytes <= output_limit_bytes.unwrap_or(u64::MAX) {
        Some(text)
    } else {
        None
    }
}

/// The fallback notice when output does not fit inline: degrade gracefully
/// under the producer's cap.
pub fn fit_completion_notice(
    job_id: &str,
    kind: &str,
    label: &str,
    status: &str,
    detail: Option<&str>,
    output_limit_bytes: Option<u64>,
) -> String {
    let prefix = format!("background job {job_id}");
    let detail_text = notice_detail(kind, label, status, detail);
    let action = "\nDone; job_output.";
    let complete = format!("{prefix}{detail_text}. Read its output with job_output.");
    let Some(max_bytes) = output_limit_bytes else {
        return complete;
    };
    if complete.len() as u64 <= max_bytes {
        return complete;
    }
    let omitted = "\n[notice truncated]";
    let fixed = format!("{prefix}{omitted}{action}");
    let fixed_bytes = fixed.len() as u64;
    if fixed_bytes <= max_bytes {
        if fixed_bytes == max_bytes {
            return fixed;
        }
        return format!(
            "{prefix}{}{omitted}{action}",
            retain_head(&detail_text, max_bytes - fixed_bytes)
        );
    }
    let compact = format!("{prefix}{action}");
    if compact.len() as u64 <= max_bytes {
        return compact;
    }
    // A partial UUID cannot identify the job. Point at the listing instead.
    let recovery = "background job ended; use job_list for id.";
    if recovery.len() as u64 <= max_bytes {
        return recovery.to_string();
    }
    retain_head("job_list", max_bytes)
}

/// Validate the non-empty `job_id` constraint.
pub fn validate_job_id(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!(
            "invalid job_id: expected a non-empty string, got {}",
            dsh_prelude::serde_json::to_string(value).expect("serialization is total")
        ));
    }
    Ok(value.to_string())
}

/// The consuming read as the model sees it: the delta, then the result
/// once, then the status line.
pub fn read_body(delta: &str, result: Option<&str>) -> String {
    match result {
        None => delta.to_string(),
        Some(result) => {
            let separator = if !delta.is_empty() && !delta.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            format!("{delta}{separator}{result}")
        }
    }
}

/// Clamp a model-supplied timeout down to the configured cap.
pub fn clamp_wait_timeout(timeout_ms: Option<u64>, wait_default: u64, wait_cap: u64) -> u64 {
    timeout_ms.unwrap_or(wait_default).min(wait_cap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(text: &str, channel: Option<&str>) -> ToolJobChunk {
        ToolJobChunk {
            at: 0,
            text: text.to_string(),
            channel: channel.map(str::to_string),
            gap_before: false,
        }
    }

    #[test]
    fn delta_renders_stdout_then_stderr_section() {
        let chunks = vec![
            chunk("out1\n", None),
            chunk("log narration", Some("log")),
            chunk("err1", Some("stderr")),
            chunk("out2", None),
        ];
        let delta = render_model_delta(&chunks, false, &[]);
        assert_eq!(delta, "out1\nout2\n[stderr]\nerr1");
    }

    #[test]
    fn lossy_read_appends_notice() {
        let chunks = vec![chunk("x", None)];
        let delta = render_model_delta(&chunks, true, &["/tmp/spill".to_string()]);
        assert!(delta.ends_with("[some output was dropped from memory; full output: /tmp/spill]"));
        let unavailable = render_model_delta(&chunks, true, &[]);
        assert!(unavailable.contains("(unavailable)"));
    }

    #[test]
    fn status_line_shape() {
        assert_eq!(status_line("running", None), "[status: running]");
        assert_eq!(
            status_line("failed", Some("exit code: 3")),
            "[status: failed, exit code: 3]"
        );
    }

    #[test]
    fn completion_notice_fitting() {
        let inline = inline_completion_notice(
            "bash-abc",
            "bash",
            "echo hi",
            "completed",
            Some("exit code: 0"),
            "hi\n",
            2048,
            None,
        );
        assert!(inline.is_some());
        let text = inline.expect("inline");
        assert!(text.starts_with("background job bash-abc (bash: echo hi) finished [status: completed, exit code: 0]. Output:\nhi"));
        // Tiny cap forces fallback.
        let none = inline_completion_notice(
            "bash-abc",
            "bash",
            "echo hi",
            "completed",
            None,
            "big",
            4,
            None,
        );
        assert!(none.is_none());
        let fitted =
            fit_completion_notice("bash-abc", "bash", "echo hi", "completed", None, Some(30));
        assert!(fitted.len() <= 30);
    }

    #[test]
    fn retention_is_utf8_safe() {
        let text = "ab\u{1f600}cd";
        let tail = retain_tail(text, 5);
        assert!(tail.ends_with("cd"));
        assert!(!tail.contains('\u{fffd}'));
    }
}
