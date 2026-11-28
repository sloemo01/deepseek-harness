//! Tool-output spill policy primitives ported from `packages/spill/spill-policy`.
//!
//! The plugin integration in TypeScript hooks Cordis tool lifecycle events. In
//! the Rust migration this unit owns the externally visible retention and
//! notice behavior as pure, directly testable functions; orchestration crates
//! can call them without duplicating the subtle head/tail or persistence rules.

use dsh_spill_spill::units::u029b::SpillRef;
use serde::{Deserialize, Serialize};

/// Attachment metadata carried by an image block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub attachment_id: String,
    pub media_type: String,
    pub width: u32,
    pub height: u32,
}

/// Content whose text can be split and whose images must remain whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RetainableBlock {
    Text { text: String },
    Image { attachment: ImageAttachment },
}

/// Retained ends and exact quantities excluded from their original sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedContent {
    pub head: Vec<RetainableBlock>,
    pub tail: Vec<RetainableBlock>,
    pub omitted_bytes: usize,
    pub omitted_images: usize,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_slice(text: &str, length: usize, tail: bool) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let total = units.len();
    let mut cut = if tail {
        total.saturating_sub(length)
    } else {
        length.min(total)
    };
    if cut > 0 && cut < total {
        let previous = units[cut - 1];
        let current = units[cut];
        if (0xd800..=0xdbff).contains(&previous) && (0xdc00..=0xdfff).contains(&current) {
            if tail { cut += 1 } else { cut -= 1 }
        }
    }
    let slice = if tail { &units[cut..] } else { &units[..cut] };
    String::from_utf16(slice).unwrap_or_default()
}

fn fit_text<F>(text: &str, budget: usize, tail: bool, price: &F) -> String
where
    F: Fn(&RetainableBlock) -> usize,
{
    let mut low = 0usize;
    let mut high = utf16_len(text);
    while low < high {
        let middle = (low + high).div_ceil(2);
        let candidate = utf16_slice(text, middle, tail);
        let block = RetainableBlock::Text {
            text: candidate.clone(),
        };
        if candidate.is_empty() || price(&block) <= budget {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    utf16_slice(text, low, tail)
}

fn byte_len(blocks: &[RetainableBlock]) -> usize {
    blocks
        .iter()
        .map(|block| match block {
            RetainableBlock::Text { text } => text.len(),
            RetainableBlock::Image { .. } => 0,
        })
        .sum()
}

fn image_count(blocks: &[RetainableBlock]) -> usize {
    blocks
        .iter()
        .filter(|block| matches!(block, RetainableBlock::Image { .. }))
        .count()
}

/// Retain contiguous head/tail content without moving or partially retaining
/// an image. Each end receives half the budget; unused space at an indivisible
/// image remains unused, exactly as in the TypeScript implementation.
pub fn retain_content<F>(content: &[RetainableBlock], budget: usize, price: F) -> RetainedContent
where
    F: Fn(&RetainableBlock) -> usize,
{
    let mut head = Vec::new();
    let mut tail = Vec::new();
    let mut first = 0usize;
    let mut last = content.len() as isize - 1;
    let mut head_characters = 0usize;
    let mut remaining = budget.div_ceil(2);

    while first as isize <= last {
        let block = &content[first];
        let cost = price(block);
        if cost <= remaining {
            head.push(block.clone());
            remaining -= cost;
            first += 1;
            continue;
        }
        if let RetainableBlock::Text { text } = block {
            let text = fit_text(text, remaining, false, &price);
            head_characters = utf16_len(&text);
            if !text.is_empty() {
                head.push(RetainableBlock::Text { text });
            }
        }
        break;
    }

    remaining = budget / 2;
    while last >= first as isize {
        let original = &content[last as usize];
        let block;
        let candidate = if last == first as isize {
            match original {
                RetainableBlock::Text { text } => {
                    block = RetainableBlock::Text {
                        text: utf16_slice(
                            text,
                            utf16_len(text).saturating_sub(head_characters),
                            true,
                        ),
                    };
                    &block
                }
                RetainableBlock::Image { .. } => original,
            }
        } else {
            original
        };
        let cost = price(candidate);
        if cost <= remaining {
            tail.push(candidate.clone());
            remaining -= cost;
            last -= 1;
            continue;
        }
        if let RetainableBlock::Text { text } = candidate {
            let text = fit_text(text, remaining, true, &price);
            if !text.is_empty() {
                tail.push(RetainableBlock::Text { text });
            }
        }
        break;
    }
    tail.reverse();
    RetainedContent {
        omitted_bytes: byte_len(content) - byte_len(&head) - byte_len(&tail),
        omitted_images: image_count(content) - image_count(&head) - image_count(&tail),
        head,
        tail,
    }
}

/// Omission quantities supported by retention notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Omitted {
    None,
    Exact(usize),
    Unknown,
}

/// Standardized omission wording used by the persisted notice format.
pub fn describe_omitted(omitted: Omitted, unit: &str) -> String {
    match omitted {
        Omitted::None => String::new(),
        Omitted::Exact(count) => format!("Omitted {count} {unit}."),
        Omitted::Unknown => format!("More {unit} were omitted."),
    }
}

/// Format the notice appended to a retained preview, preserving the persisted
/// spelling byte-for-byte.
pub fn format_spill_notice(omitted: Omitted, reference: &SpillRef, images: usize) -> String {
    let image_notice = if images > 0 {
        format!(" Omitted {images} images.")
    } else {
        String::new()
    };
    format!(
        "({}{} Full formatted result stored at: {}. {})",
        describe_omitted(omitted, "bytes"),
        image_notice,
        reference.locator.0,
        reference.retrieval_hint
    )
}

fn is_omission(text: &str) -> bool {
    let mut text = text;
    if let Some(position) = text.rfind(" Omitted ") {
        let suffix = &text[position..];
        if suffix.ends_with(" images.") {
            let digits = suffix
                .strip_prefix(" Omitted ")
                .and_then(|rest| rest.strip_suffix(" images."))
                .unwrap_or("");
            if digits.is_empty()
                || !digits.chars().all(|ch| ch.is_ascii_digit())
                || digits.starts_with('0')
            {
                return false;
            }
            text = &text[..position];
        }
    }
    if text.is_empty() || text == "More bytes were omitted." {
        return true;
    }
    let Some(rest) = text.strip_prefix("Omitted ") else {
        return false;
    };
    let Some(count) = rest.strip_suffix(" bytes.") else {
        return false;
    };
    !count.is_empty() && count.chars().all(|ch| ch.is_ascii_digit()) && count.parse::<u64>().is_ok()
}

/// Recognize a final spill-policy notice in persisted text, including
/// notice-only output. This identifies the text convention, not authenticated
/// tool-output origin.
pub fn has_spill_notice(text: &str) -> bool {
    if !text.ends_with(')') {
        return false;
    }
    let body = &text[..text.len() - 1];
    let mut candidates = Vec::new();
    if let Some(index) = body.rfind("\n\n(") {
        candidates.push(&body[index + 2..]);
    }
    candidates.push(body);
    for candidate in candidates {
        let Some(location) = candidate.find(" Full formatted result stored at: ") else {
            continue;
        };
        if candidate.starts_with('(')
            && is_omission(&candidate[1..location])
            && candidate[location + 34..].contains(". ")
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_spill_spill::units::u029b::SpillLocator;

    #[test]
    fn notice_format_is_stable() {
        let reference = SpillRef {
            locator: SpillLocator("/tmp/spill.txt".into()),
            bytes: 10,
            retrieval_hint: "Use read with offset/limit, or grep this path to search within it."
                .into(),
        };
        assert_eq!(
            format_spill_notice(Omitted::Exact(12), &reference, 2),
            "(Omitted 12 bytes. Omitted 2 images. Full formatted result stored at: /tmp/spill.txt. Use read with offset/limit, or grep this path to search within it.)"
        );
    }

    #[test]
    fn unicode_cuts_do_not_split_surrogate_pairs() {
        let content = vec![RetainableBlock::Text {
            text: "a😀bcdef".into(),
        }];
        let retained = retain_content(&content, 2, |_| 1);
        let text = match &retained.head[0] {
            RetainableBlock::Text { text } => text,
            _ => panic!("expected text"),
        };
        assert!(text.is_char_boundary(text.len()));
    }
}
