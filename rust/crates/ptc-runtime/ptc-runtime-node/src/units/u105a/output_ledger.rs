//! Combined byte accounting for retained program output and terminal data.

use serde_json::Value;

use super::output_json::{
    json_string_bytes_up_to, json_value_bytes_up_to, truncate_json_string_bytes,
};
use super::types::{PtcOutput, PtcRunFailure, PtcRunFailureKind, PtcRunResult};

fn entry_bytes(entry: &PtcOutput, available: usize) -> Option<usize> {
    match entry {
        PtcOutput::Text { text } => json_string_bytes_up_to(text, available),
        PtcOutput::Image { .. } => {
            let value = serde_json::to_value(entry).ok()?;
            json_value_bytes_up_to(&value, available)
        }
    }
}

/// One run's combined outer-output ledger. Binding values intentionally never
/// enter this budget; only ordered program output and terminal completion or
/// diagnostic data do.
pub struct OutputLedger {
    bytes: usize,
    entries: usize,
    max_bytes: usize,
    /// Whether any output or terminal diagnostic was truncated/discarded.
    pub truncated: bool,
}

impl OutputLedger {
    /// Start accounting for one result. The initial two bytes are `[]`.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            bytes: 2,
            entries: 0,
            max_bytes,
            truncated: false,
        }
    }

    /// Admit one ordered output entry. On overflow a text entry contributes
    /// its longest fitting serialized prefix, while an image is dropped whole.
    /// Returns whether the complete entry was retained.
    pub fn admit(&mut self, entry: &PtcOutput, sink: &mut Vec<PtcOutput>) -> bool {
        if self.truncated {
            return false;
        }
        let separator = usize::from(self.entries > 0);
        let remaining = self.max_bytes.saturating_sub(self.bytes + separator);
        let Some(bytes) = entry_bytes(entry, remaining) else {
            self.truncated = true;
            if let PtcOutput::Text { text } = entry {
                let prefix = truncate_json_string_bytes(text, remaining);
                if !prefix.is_empty() {
                    sink.push(PtcOutput::Text { text: prefix });
                }
            }
            return false;
        };
        self.bytes += bytes + separator;
        self.entries += 1;
        sink.push(entry.clone());
        true
    }

    /// Finalize a successful absent-or-JSON completion against the combined cap.
    pub fn success(self, output: &[PtcOutput], value: Option<&Value>) -> PtcRunResult {
        let value_bytes = match value {
            None => Some(0),
            Some(value) => json_value_bytes_up_to(value, self.max_bytes.saturating_sub(2)),
        };
        match value_bytes {
            None => {
                let max_bytes = self.max_bytes;
                self.failure(
                    output,
                    PtcRunFailure {
                        kind: PtcRunFailureKind::OutputLimit,
                        message: format!("completion value exceeded {} bytes", max_bytes),
                    },
                )
            }
            Some(terminal_bytes) => {
                let (output, output_truncated) = self.retain(output, terminal_bytes);
                PtcRunResult {
                    output,
                    output_truncated,
                    value: value.cloned(),
                    error: None,
                }
            }
        }
    }

    /// Finalize a failure, prioritizing its terminal diagnostic over output.
    pub fn failure(mut self, output: &[PtcOutput], error: PtcRunFailure) -> PtcRunResult {
        let message = truncate_json_string_bytes(&error.message, self.max_bytes.saturating_sub(2));
        if message != error.message {
            self.truncated = true;
        }
        let terminal_bytes = json_string_bytes_up_to(&message, usize::MAX).unwrap_or(2);
        let (output, output_truncated) = self.retain(output, terminal_bytes);
        PtcRunResult {
            output,
            output_truncated,
            value: None,
            error: Some(PtcRunFailure { message, ..error }),
        }
    }

    /// Keep an ordered output prefix after reserving bytes for terminal data.
    fn retain(
        mut self,
        output: &[PtcOutput],
        terminal_bytes: usize,
    ) -> (Vec<PtcOutput>, Option<bool>) {
        let mut retained = Vec::new();
        let mut ledger = OutputLedger::new(self.max_bytes.saturating_sub(terminal_bytes));
        for entry in output {
            if !ledger.admit(entry, &mut retained) {
                break;
            }
        }
        self.truncated |= ledger.truncated;
        (retained, self.truncated.then_some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> PtcOutput {
        PtcOutput::Text { text: text.into() }
    }

    #[test]
    fn text_overflow_retains_exact_json_prefix() {
        let mut ledger = OutputLedger::new(8);
        let mut out = Vec::new();
        assert!(!ledger.admit(&text("abcdef"), &mut out));
        assert_eq!(out, vec![text("abcd")]);
        assert!(ledger.truncated);
    }

    #[test]
    fn terminal_failure_takes_priority_over_output() {
        let result = OutputLedger::new(12).failure(
            &[text("abcdef")],
            PtcRunFailure {
                kind: PtcRunFailureKind::Exception,
                message: "boom".into(),
            },
        );
        assert_eq!(result.error.as_ref().unwrap().message, "boom");
        assert_eq!(result.output, vec![text("ab")]);
        assert_eq!(result.output_truncated, Some(true));
    }
}
