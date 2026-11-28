use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{self, App, FocusHandle, FontWeight, IntoElement, Window, div, prelude::*, px},
};
use std::{ops::Range, rc::Rc};

pub const RULE_ORDER: i32 = 20;

/// One confirmed span in original UTF-16 coordinates, matching the UserText rule contract.
#[derive(Debug, PartialEq, Eq)]
pub struct SkillMatch<'a> {
    pub range: Range<usize>,
    pub name: &'a str,
}

fn js_space(ch: char) -> bool {
    matches!(ch, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// Read the caller's facts only after finding a syntactically eligible token.
pub fn next_reference<'a, 'b>(
    text: &'a str,
    from: usize,
    read_names: impl FnOnce() -> Option<&'b [String]>,
) -> Option<SkillMatch<'a>> {
    let mut facts = Some(read_names);
    let mut names = None;
    let mut boundary = true;
    let mut offset = 0;
    for (byte, ch) in text.char_indices() {
        if boundary && ch == '/' && offset >= from {
            let tail = &text[byte + 1..];
            let length = tail
                .bytes()
                .take_while(|v| v.is_ascii_alphanumeric() || matches!(v, b'_' | b'-'))
                .count();
            if length > 0 && tail[length..].chars().next().is_none_or(js_space) {
                if let Some(read) = facts.take() {
                    names = read();
                    if names.is_none_or(<[_]>::is_empty) {
                        return None;
                    }
                }
                let name = &tail[..length];
                if names.is_some_and(|names| names.iter().any(|item| item == name)) {
                    return Some(SkillMatch {
                        range: offset..offset + length + 1,
                        name,
                    });
                }
            }
        }
        boundary = js_space(ch);
        offset += ch.len_utf16();
    }
    None
}

/// Skill reference label. Render inline at the host's font size and line height.
pub struct SkillReference {
    pub name: String,
    pub raw: String,
    /// Absent for non-interactive previews.
    pub action: Option<ReferenceAction>,
}

pub type ActivateReference = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// Session-bound activation and the inline host's live text selection.
pub struct ReferenceAction {
    pub focus: FocusHandle,
    pub has_selection: Rc<dyn Fn() -> bool>,
    pub activate: ActivateReference,
}

struct RawTooltip(String);

impl gpui::Render for RawTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let palette = &cx.theme().palette;
        div()
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary)
            .text_size(px(11.))
            .rounded(px(4.))
            .px(px(6.))
            .py(px(3.))
            .child(self.0.clone())
    }
}

impl SkillReference {
    /// GPUI leaf for an inline text host. Identity is supplied by the keyed UserText owner.
    pub fn element(self, id: gpui::ElementId, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let palette = &theme.palette;
        let label = format!("/{}", self.name);
        let tooltip = self.raw;
        let mut chip = div()
            .id(id)
            .font_family(theme.typography.code_family.clone())
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.alias_state_business_primary)
            .child(label)
            .tooltip(move |_, cx| cx.new(|_| RawTooltip(tooltip.clone())).into());
        if let Some(action) = self.action {
            let name = self.name;
            chip = chip
                .track_focus(&action.focus)
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .text_color(palette.alias_link)
                .hover(|s| s.underline())
                .focus(|s| s.underline())
                .on_click(move |event, window, cx| {
                    if event.is_keyboard()
                        || (event.click_count() <= 1 && !(action.has_selection)())
                    {
                        (action.activate)(&name, window, cx);
                    }
                });
        } else {
            chip = chip.mx(px(2.));
        }
        chip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_facts_only_for_whitespace_delimited_ascii_tokens() {
        assert_eq!(
            next_reference("(/a) /b, /é /a/b", 0, || panic!("read names")),
            None
        );
        let names = ["a_b-2".to_owned(), "A".to_owned()];
        assert_eq!(
            next_reference("🦀\u{feff}/a_b-2 /a /A", 0, || Some(&names)),
            Some(SkillMatch {
                range: 3..9,
                name: "a_b-2"
            })
        );
        assert_eq!(
            next_reference("🦀 /a_b-2 /a /A", 4, || Some(&names)),
            Some(SkillMatch {
                range: 13..15,
                name: "A"
            })
        );
    }
}
