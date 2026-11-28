//! Spill policy: decides whether tool output stays inline or spills to disk,
//! builds head+tail previews, and formats model-visible spill notices.
//!
//! Ported from `packages/spill/spill-policy/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Configurable thresholds for tool output spilling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SpillPolicyConfig {
    pub max_inline_bytes: usize,
    pub preview_head_bytes: usize,
    pub preview_tail_bytes: usize,
    pub retention_days: u32,
}

impl Default for SpillPolicyConfig {
    fn default() -> Self {
        Self {
            max_inline_bytes: 32 * 1024,
            preview_head_bytes: 4 * 1024,
            preview_tail_bytes: 4 * 1024,
            retention_days: 7,
        }
    }
}

/// Decision produced by `evaluate_spill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpillDecision {
    Inline,
    Spill {
        total_bytes: usize,
        head_preview: String,
        tail_preview: String,
    },
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

/// Evaluate whether `output` exceeds `config.max_inline_bytes` and compute UTF-8-safe previews.
pub fn evaluate_spill(output: &str, config: &SpillPolicyConfig) -> SpillDecision {
    if output.len() <= config.max_inline_bytes {
        return SpillDecision::Inline;
    }
    let head_end = floor_char_boundary(output, config.preview_head_bytes);
    let tail_start = ceil_char_boundary(
        output,
        output.len().saturating_sub(config.preview_tail_bytes),
    );
    SpillDecision::Spill {
        total_bytes: output.len(),
        head_preview: output[..head_end].to_owned(),
        tail_preview: if tail_start > head_end {
            output[tail_start..].to_owned()
        } else {
            String::new()
        },
    }
}

/// Format the model-visible spilled output preview + file path notice.
pub fn format_spill_notice(
    head_preview: &str,
    tail_preview: &str,
    spill_path: &str,
    total_bytes: usize,
) -> String {
    let mut out = String::new();
    out.push_str(head_preview);
    out.push_str(&format!(
        "\n\n... [output spilled: {total_bytes} bytes saved to {spill_path}] ...\n\n"
    ));
    out.push_str(tail_preview);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_vs_spill_decision_and_utf8_safety() {
        let cfg = SpillPolicyConfig {
            max_inline_bytes: 16,
            preview_head_bytes: 6,
            preview_tail_bytes: 6,
            retention_days: 7,
        };
        assert_eq!(evaluate_spill("short", &cfg), SpillDecision::Inline);
        let big = "hello-world-0123456789-abcdef";
        match evaluate_spill(big, &cfg) {
            SpillDecision::Spill {
                total_bytes,
                head_preview,
                tail_preview,
            } => {
                assert_eq!(total_bytes, big.len());
                assert_eq!(head_preview, "hello-");
                assert_eq!(tail_preview, "abcdef");
                let notice =
                    format_spill_notice(&head_preview, &tail_preview, "/tmp/x.txt", total_bytes);
                assert!(notice.contains("/tmp/x.txt"));
            }
            SpillDecision::Inline => panic!("expected spill"),
        }
    }
}
