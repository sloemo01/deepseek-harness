//! Confirmed `/goal` token matching and its display-only inline reference chip.

use std::ops::Range;

use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{self, App, FontWeight, IntoElement, Window, div, prelude::*, px},
};

pub const RULE_ID: &str = "command";
pub const RULE_ORDER: i32 = 20;

/// Confirmed command span in the original string's UTF-16 coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandRange<'a> {
    pub start: usize,
    pub end: usize,
    pub name: &'a str,
}

/// The nearest valid command range offered at one UserText scan offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandMatch<'a> {
    pub range: Range<usize>,
    pub name: &'a str,
}

fn js_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}'
            | ' '
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Convert a UTF-16 offset to a byte offset. Offsets inside a surrogate pair
/// cannot address a Rust scalar sequence and therefore cannot be an exact match.
fn byte_at_utf16(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == offset {
            return Some(byte);
        }
        let next = units + ch.len_utf16();
        if offset < next {
            return None;
        }
        units = next;
    }
    (units == offset).then_some(text.len())
}

fn slice_utf16<'a>(text: &'a str, range: Range<usize>) -> Option<&'a str> {
    let start = byte_at_utf16(text, range.start)?;
    let end = byte_at_utf16(text, range.end)?;
    (start <= end).then_some(&text[start..end])
}

fn before_utf16(text: &str, offset: usize) -> Option<char> {
    let byte = byte_at_utf16(text, offset)?;
    text[..byte].chars().next_back()
}

fn at_utf16(text: &str, offset: usize) -> Option<char> {
    let byte = byte_at_utf16(text, offset)?;
    text[byte..].chars().next()
}

/// The regex oracle first tests `/(?<!\S)\//gu`; facts are read only after a
/// slash at a whitespace token boundary exists at or after `from`.
fn has_boundary_slash(text: &str, from: usize) -> bool {
    let mut boundary = true;
    let mut units = 0;
    for ch in text.chars() {
        if boundary && ch == '/' && units >= from {
            return true;
        }
        boundary = js_space(ch);
        units += ch.len_utf16();
    }
    false
}

/// Return the nearest exact confirmed command range. Facts may be unordered;
/// equal starts resolve to the longest end, matching the TypeScript rule.
pub fn match_command_reference<'a>(
    text: &str,
    from: usize,
    commands: Option<&'a [CommandRange<'a>]>,
) -> Option<CommandMatch<'a>> {
    if !has_boundary_slash(text, from) {
        return None;
    }
    let length = utf16_len(text);
    let mut best: Option<CommandMatch<'a>> = None;
    for command in commands? {
        let expected = format!("/{}", command.name);
        if command.start < from
            || command.end > length
            || slice_utf16(text, command.start..command.end) != Some(expected.as_str())
            || (command.start != 0
                && before_utf16(text, command.start).is_none_or(|ch| !js_space(ch)))
            || (command.end != length && at_utf16(text, command.end).is_none_or(|ch| !js_space(ch)))
        {
            continue;
        }
        let replace = match &best {
            None => true,
            Some(best) => {
                command.start < best.range.start
                    || (command.start == best.range.start && command.end > best.range.end)
            }
        };
        if replace {
            best = Some(CommandMatch {
                range: command.start..command.end,
                name: command.name,
            });
        }
    }
    best
}

struct RawTooltip(String);

impl gpui::Render for RawTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let palette = &cx.theme().palette;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded_md()
            .max_w(px(360.))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

/// Display-only command reference. Execution belongs to the original command input.
pub struct GoalCommandReference {
    pub name: String,
    pub raw: String,
}

impl GoalCommandReference {
    /// GPUI leaf for an inline UserText host. The host owns identity and line flow.
    pub fn element(self, id: gpui::ElementId, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let palette = &theme.palette;
        let raw = self.raw;
        div()
            .id(id)
            .mx(px(2.))
            .font_family(theme.typography.code_family.clone())
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.alias_state_business_primary)
            .child(format!("/{}", self.name))
            .tooltip(move |_, cx| cx.new(|_| RawTooltip(raw.clone())).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges<'a>(values: &[(usize, usize, &'a str)]) -> Vec<CommandRange<'a>> {
        values
            .iter()
            .map(|&(start, end, name)| CommandRange { start, end, name })
            .collect()
    }

    #[test]
    fn reads_no_facts_without_a_slash_token_boundary() {
        let commands = ranges(&[(0, 5, "goal")]);
        assert_eq!(match_command_reference("plain prefix/goal", 0, None), None);
        assert_eq!(
            match_command_reference("plain prefix/goal", 0, Some(&commands)),
            None
        );
    }

    #[test]
    fn chooses_nearest_then_longest_valid_range() {
        let text = "/goal /goal /goal plain";
        let commands = ranges(&[
            (12, 17, "goal"),
            (6, 17, "goal"),
            (0, 5, "goal"),
            (6, 11, "goal"),
            (0, 5, "goal"),
        ]);
        assert_eq!(
            match_command_reference(text, 0, Some(&commands))
                .unwrap()
                .range,
            0..5
        );
        assert_eq!(
            match_command_reference(text, 5, Some(&commands))
                .unwrap()
                .range,
            6..11
        );
        assert_eq!(
            match_command_reference(text, 11, Some(&commands))
                .unwrap()
                .range,
            12..17
        );
        assert_eq!(match_command_reference(text, 17, Some(&commands)), None);
    }

    #[test]
    fn rejects_misspelled_ranges_and_non_boundaries() {
        for (text, start, end) in [
            (" /goalx", 1, 6),
            (" /other x/goal", 9, 14),
            (" /goal", 1, 7),
            (" /goal", 20, 25),
        ] {
            let commands = ranges(&[(start, end, "goal")]);
            assert_eq!(match_command_reference(text, 0, Some(&commands)), None);
        }
    }

    #[test]
    fn uses_original_utf16_offsets() {
        let commands = ranges(&[(3, 8, "goal")]);
        assert_eq!(
            match_command_reference("🙂 /goal body /goal", 0, Some(&commands)),
            Some(CommandMatch {
                range: 3..8,
                name: "goal"
            })
        );
        let bad = ranges(&[(1, 6, "goal")]);
        assert_eq!(match_command_reference("x/goal", 1, Some(&bad)), None);
    }
}
