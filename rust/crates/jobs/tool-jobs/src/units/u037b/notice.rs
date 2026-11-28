//! Port of the notice construction in `index.ts`: byte-bounded completion
//! notices, inline output carriage, and result finalization helpers.

use dsh_prelude::serde_json::{Value, json};

use super::render::{public_job, status_line_of};
use super::{JobRead, JobView};

/// The durable one-line bound of every context summary (`dsh-llm`).
pub const CONTEXT_SUMMARY_MAX_CHARS: usize = 120;

/// Bound one notice summary to the durable one-line bound, exactly as
/// `boundContextSummary` does.
pub fn bound_context_summary(summary: &str) -> String {
    if summary.chars().count() <= CONTEXT_SUMMARY_MAX_CHARS {
        return summary.to_owned();
    }
    let mut out: String = summary
        .chars()
        .take(CONTEXT_SUMMARY_MAX_CHARS - 1)
        .collect();
    out.push('…');
    out
}

fn byte_length(text: &str) -> usize {
    text.len()
}

/// Cut `text` to at most `max_bytes` UTF-8 bytes without splitting multibyte
/// characters, keeping the tail — the `TextRetainer` `tail` contract.
pub fn retain_tail(text: &str, max_bytes: usize) -> String {
    if byte_length(text) <= max_bytes {
        return text.to_string();
    }
    let mut start = text.len() - max_bytes;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

/// Cut `text` to at most `max_bytes` UTF-8 bytes without splitting multibyte
/// characters, keeping the head — the `TextRetainer` `head` contract.
pub fn retain_head(text: &str, max_bytes: usize) -> String {
    if byte_length(text) <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// `fitWithSuffix`: keep `content` followed by `suffix` within `maxBytes`,
/// tail-truncating the content ahead of the fixed omission marker and suffix.
pub fn fit_with_suffix(
    content: &str,
    suffix: &str,
    max_bytes: Option<usize>,
    omitted: &str,
) -> String {
    let complete = format!("{content}{suffix}");
    if max_bytes.is_none() || byte_length(&complete) <= max_bytes.unwrap() {
        return complete;
    }
    let max_bytes = max_bytes.unwrap();
    let fixed = format!(
        "{}{}",
        if content.ends_with(omitted.trim_start()) {
            ""
        } else {
            omitted
        },
        suffix
    );
    let fixed_bytes = byte_length(&fixed);
    if fixed_bytes >= max_bytes {
        return retain_tail(&fixed, max_bytes);
    }
    format!("{}{}", retain_tail(content, max_bytes - fixed_bytes), fixed)
}

/// One-line account of a settled job for the `notice` form's collapsed row.
pub fn completion_summary(job: &JobView) -> String {
    bound_context_summary(&format!(
        "{} {} {}",
        job.kind,
        job.label,
        status_line_of(&public_job(job))
    ))
}

/// The job's label as a notice names it: the first non-empty line, bounded
/// like a notice summary. The model wrote the full command and holds the job id.
/// Returns ` (kind: label) finished [status: …]`.
pub fn notice_detail(job: &JobView) -> String {
    let text = job.label.trim_start();
    let label = match text.find('\n') {
        None => bound_context_summary(text),
        Some(newline) => bound_context_summary(&format!("{}…", &text[..newline])),
    };
    format!(
        " ({}: {}) finished {}",
        job.kind,
        label,
        status_line_of(&public_job(job))
    )
}

/// The notice that carries the job's output and final result, when the
/// complete text fits both `max_bytes` and the producer's cap.
pub fn inline_completion_notice(job: &JobView, output: &str, max_bytes: usize) -> Option<String> {
    let head = format!("background job {}{}", job.id, notice_detail(job));
    let text = if output.is_empty() {
        format!("{head}. No new output.")
    } else {
        // The TypeScript `replace(/\n$/, '')` removes exactly one trailing newline.
        let trimmed = output.strip_suffix('\n').unwrap_or(output);
        format!("{head}. Output:\n{trimmed}")
    };
    let bytes = byte_length(&text);
    if bytes <= max_bytes && bytes as u64 <= job.output_limit_bytes.unwrap_or(u64::MAX) {
        Some(text)
    } else {
        None
    }
}

/// The completion notice that leaves the output for `job_output`, bounded to
/// the producer's cap with progressively weaker fallbacks.
pub fn fit_completion_notice(job: &JobView) -> String {
    let prefix = format!("background job {}", job.id);
    let detail = notice_detail(job);
    let action = "\nDone; job_output.";
    let complete = format!("{prefix}{detail}. Read its output with job_output.");
    let max_bytes = match job.output_limit_bytes {
        None => return complete,
        Some(max_bytes) => max_bytes as usize,
    };
    if byte_length(&complete) <= max_bytes {
        return complete;
    }
    let omitted = "\n[notice truncated]";
    let fixed = format!("{prefix}{omitted}{action}");
    let fixed_bytes = byte_length(&fixed);
    if fixed_bytes <= max_bytes {
        return if fixed_bytes == max_bytes {
            fixed
        } else {
            format!(
                "{}{}{}{}",
                prefix,
                retain_head(&detail, max_bytes - fixed_bytes),
                omitted,
                action
            )
        };
    }
    let compact = format!("{prefix}{action}");
    if byte_length(&compact) <= max_bytes {
        return compact;
    }
    // A partial UUID cannot identify the job. Point the model at the listing instead.
    let recovery = "background job ended; use job_list for id.";
    if byte_length(recovery) <= max_bytes {
        return recovery.to_string();
    }
    retain_head("job_list", max_bytes)
}

/// The consuming read as the model sees it: the delta, then the result once,
/// then the status line. Returns `(text, snapshot)`.
pub fn read_body(read: &JobRead) -> (String, super::render::PublicJobSnapshot) {
    let delta = super::render::render_model_delta(
        &read.chunks,
        read.lossy,
        &read.job.output.spill_paths.clone().unwrap_or_default(),
    );
    let text = match &read.result {
        None => delta,
        Some(result) => {
            let separator = if !delta.is_empty() && !delta.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            format!("{delta}{separator}{result}")
        }
    };
    (text, public_job(&read.job))
}

/// Extract the text of a single-text-block content array; `None` for any
/// other shape. Content blocks are JSON values at this boundary.
pub fn raw_single_text(content: &[Value]) -> Option<String> {
    if content.len() != 1 {
        return None;
    }
    let block = &content[0];
    if block.get("type")?.as_str()? != "text" {
        return None;
    }
    block.get("text")?.as_str().map(str::to_owned)
}

/// Bound one single-text content array to `max_bytes`; any other shape is
/// left for the default pipeline.
pub fn bound_single_text(content: &[Value], max_bytes: usize) -> Option<Vec<Value>> {
    let text = raw_single_text(content)?;
    Some(vec![json!({
        "type": "text",
        "text": fit_with_suffix(&text, "", Some(max_bytes), "\n[result truncated]"),
    })])
}

/// The `finalizeContent` outcome for a `job_output` result whose default
/// rendering is intact: re-bounds the output/status split within the
/// producer's cap.
pub fn finalize_job_output_content(
    value_text: &str,
    value_job: &super::render::PublicJobSnapshot,
    result_content: &[Value],
    max_bytes: usize,
) -> Option<Vec<Value>> {
    let body = if value_text.is_empty() {
        "(no new output)"
    } else {
        value_text
    };
    let content = body.strip_suffix('\n').unwrap_or(body);
    let suffix = format!("\n{}", status_line_of(value_job));
    if raw_single_text(result_content) == Some(format!("{content}{suffix}")) {
        return Some(vec![json!({
            "type": "text",
            "text": fit_with_suffix(content, &suffix, Some(max_bytes), "\n[output truncated]"),
        })]);
    }
    bound_single_text(result_content, max_bytes)
}
