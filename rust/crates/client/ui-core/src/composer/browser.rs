//! Neutral composer draft, attachment, and submit state machine.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerAttachment {
    pub id: String,
    pub name: String,
    pub media_type: Option<String>,
    pub size: u64,
    pub state: AttachmentUploadState,
    /// Host-minted staged upload receipt. Browser file paths are never trusted.
    pub receipt_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AttachmentUploadState {
    Reading,
    Uploading { loaded: u64 },
    Ready,
    Failed { message: String },
    Cancelled,
}

impl ComposerAttachment {
    pub fn is_ready(&self) -> bool {
        self.state == AttachmentUploadState::Ready
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubmitPhase {
    #[default]
    Idle,
    Submitting,
    Running,
    Failed,
}

/// UI-neutral command claim/submission state. The transport owns the actual
/// RPC; this machine prevents double-submit and controls draft clearing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserSubmitMachine {
    pub phase: SubmitPhase,
    pub active_request_id: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserSubmitOutcome {
    Accepted,
    Rejected(String),
    Finished,
    Cancelled,
}

impl BrowserSubmitMachine {
    pub fn can_submit(&self, draft: &ComposerDraft) -> bool {
        matches!(self.phase, SubmitPhase::Idle | SubmitPhase::Failed)
            && draft.has_submittable_content()
    }

    pub fn begin(&mut self, request_id: impl Into<String>) -> bool {
        if matches!(self.phase, SubmitPhase::Submitting | SubmitPhase::Running) {
            return false;
        }
        self.phase = SubmitPhase::Submitting;
        self.active_request_id = Some(request_id.into());
        self.last_error = None;
        true
    }

    pub fn finish(&mut self, outcome: BrowserSubmitOutcome) {
        match outcome {
            BrowserSubmitOutcome::Accepted => self.phase = SubmitPhase::Running,
            BrowserSubmitOutcome::Rejected(message) => {
                self.phase = SubmitPhase::Failed;
                self.last_error = Some(message);
                self.active_request_id = None;
            }
            BrowserSubmitOutcome::Finished | BrowserSubmitOutcome::Cancelled => {
                self.phase = SubmitPhase::Idle;
                self.active_request_id = None;
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposerDraft {
    pub text: String,
    pub attachments: Vec<ComposerAttachment>,
}

impl ComposerDraft {
    pub fn has_submittable_content(&self) -> bool {
        !self.text.trim().is_empty() || self.attachments.iter().any(ComposerAttachment::is_ready)
    }

    pub fn has_inflight_attachment(&self) -> bool {
        self.attachments.iter().any(|attachment| {
            matches!(
                attachment.state,
                AttachmentUploadState::Reading | AttachmentUploadState::Uploading { .. }
            )
        })
    }

    pub fn upsert_attachment(&mut self, attachment: ComposerAttachment) {
        if let Some(existing) = self
            .attachments
            .iter_mut()
            .find(|existing| existing.id == attachment.id)
        {
            *existing = attachment;
        } else {
            self.attachments.push(attachment);
        }
    }

    pub fn remove_attachment(&mut self, id: &str) -> Option<ComposerAttachment> {
        let position = self.attachments.iter().position(|item| item.id == id)?;
        Some(self.attachments.remove(position))
    }

    pub fn clear_submitted(&mut self) {
        self.text.clear();
        self.attachments.retain(|attachment| !attachment.is_ready());
    }
}

/// Number of UTF-16 code units in a Rust string. Browser selection offsets
/// use this unit even though Rust string slicing uses byte offsets.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Convert one exact browser UTF-16 offset to a Rust byte offset. Offsets in
/// the middle of a surrogate pair are invalid editor positions.
pub fn utf16_offset_to_byte(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0usize;
    for (byte, ch) in text.char_indices() {
        if units == offset {
            return Some(byte);
        }
        units += ch.len_utf16();
        if units > offset {
            return None;
        }
    }
    (units == offset).then_some(text.len())
}

/// Replace one browser selection range in a UTF-8 Rust string.
pub fn splice_utf16(text: &str, start: usize, end: usize, replacement: &str) -> Option<String> {
    let start = utf16_offset_to_byte(text, start)?;
    let end = utf16_offset_to_byte(text, end)?;
    if start > end {
        return None;
    }
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(replacement);
    out.push_str(&text[end..]);
    Some(out)
}

/// Project selected visible text as an ordinary Markdown blockquote.
pub fn format_quote_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parse one syntactically valid slash-command line using the Host command
/// grammar: lowercase command name followed by whitespace or end of line.
/// The returned input preserves its exact separator and trailing text.
pub fn parse_command_line(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('/')?;
    let mut end = 0usize;
    for (index, ch) in rest.char_indices() {
        let valid = if index == 0 {
            ch.is_ascii_lowercase()
        } else {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-')
        };
        if !valid {
            break;
        }
        end = index + ch.len_utf8();
    }
    if end == 0 {
        return None;
    }
    if !rest[..end].chars().next()?.is_ascii_lowercase() {
        return None;
    }
    let following = &rest[end..];
    if !following.is_empty() && !following.chars().next()?.is_whitespace() {
        return None;
    }
    Some((&rest[..end], following))
}

/// Extract simple whitespace-delimited `@`/`#` reference tokens for display.
/// Resolution remains the owning reference pipeline's job; these chips make
/// typed references visible without trusting them as file paths or markup.
pub fn reference_tokens(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter_map(|token| {
            let valid = token.len() > 1
                && matches!(token.chars().next(), Some('@' | '#'))
                && token[1..]
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/'));
            valid.then(|| token.to_owned())
        })
        .collect()
}

/// Browser key policy: Enter submits, Shift+Enter inserts a newline, and an
/// active IME composition never submits.
pub fn enter_submits(key: &str, shift_key: bool, composing: bool) -> bool {
    key == "Enter" && !shift_key && !composing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_rejects_double_submit() {
        let mut machine = BrowserSubmitMachine::default();
        assert!(machine.begin("r1"));
        assert!(!machine.begin("r2"));
        machine.finish(BrowserSubmitOutcome::Accepted);
        assert!(!machine.begin("r3"));
        machine.finish(BrowserSubmitOutcome::Finished);
        assert!(machine.begin("r4"));
    }

    #[test]
    fn ime_enter_does_not_submit() {
        assert!(!enter_submits("Enter", false, true));
        assert!(enter_submits("Enter", false, false));
        assert!(!enter_submits("Enter", true, false));
    }

    #[test]
    fn slash_command_parse_matches_host_grammar() {
        assert_eq!(
            parse_command_line("/plan build it"),
            Some(("plan", " build it"))
        );
        assert_eq!(parse_command_line("/compact"), Some(("compact", "")));
        assert_eq!(parse_command_line("/Plan"), None);
        assert_eq!(parse_command_line("text /plan"), None);
    }

    #[test]
    fn reference_tokens_are_plain_text() {
        assert_eq!(
            reference_tokens("see @src/main.rs and #issue-1"),
            vec!["@src/main.rs", "#issue-1"]
        );
        assert!(reference_tokens("<script>@x</script>").is_empty());
    }

    #[test]
    fn utf16_selection_mapping_handles_astral_text() {
        let text = "a🐳b";
        assert_eq!(utf16_len(text), 4);
        assert_eq!(utf16_offset_to_byte(text, 1), Some(1));
        assert_eq!(utf16_offset_to_byte(text, 2), None);
        assert_eq!(splice_utf16(text, 1, 3, "x").as_deref(), Some("axb"));
    }

    #[test]
    fn quote_format_prefixes_every_line() {
        assert_eq!(format_quote_text("a\r\nb"), "> a\n> b");
    }
}
