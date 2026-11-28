//! The job output panel: a native GPUI port of `ui-primitives/TerminalBlock`
//! as `JobsSection` configures it — no run-state dot (the row above carries
//! it), no line cap (the output region scrolls within `--dsl-terminal-output-max-height`),
//! pre-wrap command and output, copy control over the command label. The
//! generic primitive has no owning Rust lane yet; this module implements the
//! exact configuration this unit renders and documents the geometry in
//! `style::panel`.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    App, ClipboardItem, FontStyle, FontWeight, HighlightStyle, Hsla, ScrollHandle, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, Window, div, px,
};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, Palette};

use super::ansi::{self, AnsiColor, AnsiStyle, TokenColor};
use super::copy::JobsCopy;
use super::style::panel as geometry;

/// One output line rendered with the terminal density.
pub struct TerminalPanel {
    /// The command, rendered verbatim after the prompt label.
    pub command: String,
    /// Accumulated output tail, still carrying ANSI escapes.
    pub output: String,
    /// The job is still live.
    pub running: bool,
    /// Copy-control feedback (`copied` for one second after an accepted write).
    pub copied: bool,
    /// Scroll state of the output region, retained across renders.
    pub scroll: ScrollHandle,
}

fn token_color(token: TokenColor, p: &Palette) -> Hsla {
    match token {
        TokenColor::LabelPrimary => p.alias_label_primary.into(),
        TokenColor::LabelTertiary => p.alias_label_tertiary.into(),
        TokenColor::ErrorPrimary => p.alias_state_error_primary.into(),
        TokenColor::ErrorSecondary => p.alias_state_error_secondary.into(),
        TokenColor::SuccessPrimary => p.alias_state_success_primary.into(),
        TokenColor::SuccessSecondary => p.alias_state_success_secondary.into(),
        TokenColor::WarnPrimary => p.alias_state_warn_primary.into(),
        TokenColor::WarnSecondary => p.alias_state_warn_secondary.into(),
        TokenColor::BusinessPrimary => p.alias_state_business_primary.into(),
        TokenColor::StaticBlue400 => p.static_blue_400.into(),
        TokenColor::StaticBlue500 => p.static_blue_500.into(),
        TokenColor::StaticBlue600 => p.static_blue_600.into(),
    }
}

fn highlight(style: &AnsiStyle, p: &Palette) -> HighlightStyle {
    HighlightStyle {
        color: style.color.map(|c| match c {
            AnsiColor::Token(token) => token_color(token, p),
            AnsiColor::Literal(rgb) => rgb.into(),
        }),
        font_weight: style.bold.then_some(FontWeight::BOLD),
        font_style: style.italic.then_some(FontStyle::Italic),
        background_color: style.background.map(Into::into),
        underline: style.underline.then_some(UnderlineStyle {
            thickness: px(1.0),
            ..Default::default()
        }),
        strikethrough: style.strikethrough.then_some(StrikethroughStyle {
            thickness: px(1.0),
            ..Default::default()
        }),
        fade_out: style.dim.then_some(0.7),
    }
}

/// `TerminalBlock`'s parsed-line rule: a trailing newline terminator is not an
/// extra blank line. Lines are judged on the PARSED text so output of only
/// escapes renders the placeholder instead.
pub fn visible_lines(text: &str) -> Vec<ansi::AnsiLine> {
    let parsed = ansi::parse_ansi_lines(text);
    let terminated = parsed.len() > 1
        && parsed
            .last()
            .is_some_and(|last| last.iter().all(|span| span.text.is_empty()));
    if terminated {
        parsed[..parsed.len() - 1].to_vec()
    } else {
        parsed
    }
}

/// Whether the parsed lines carry anything visible (`text.trim() === ''` per span).
pub fn lines_empty(lines: &[ansi::AnsiLine]) -> bool {
    lines
        .iter()
        .all(|line| line.iter().all(|span| span.text.trim().is_empty()))
}

fn styled_line(line: &[ansi::AnsiSpan], p: &Palette) -> impl IntoElement {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in line {
        let start = text.len();
        text.push_str(&span.text);
        if let Some(style) = &span.style {
            if start < text.len() {
                highlights.push((start..text.len(), highlight(style, p)));
            }
        }
    }
    StyledText::new(SharedString::from(text)).with_highlights(highlights)
}

/// Render the output panel (`css.panel` wrapping `[data-terminal]`).
///
/// `on_copy` receives the command label (`copyText` in the oracle) and writes
/// it through the platform clipboard; the caller owns the `copied` feedback
/// timer and re-render.
pub fn render_panel(
    panel: &TerminalPanel,
    copy: &JobsCopy,
    on_copy: impl Fn(&mut Window, &mut App) + 'static,
    cx: &mut App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let font_size = cx.theme().typography.code_font_size;
    let code_family = cx.theme().typography.code_family.clone();
    let lines = visible_lines(&panel.output);
    let empty = lines_empty(&lines);
    // `body = !background && (!running || !empty)`; the jobs panel never sets background.
    let body = !panel.running || !empty;

    // One prompt row per command line; a trailing newline is a terminator.
    let command_body = panel.command.strip_suffix('\n').unwrap_or(&panel.command);
    let prompt_rows: Vec<_> = command_body
        .split('\n')
        .map(|line| {
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .min_w_0()
                .line_height(px(geometry::LINE_HEIGHT))
                .child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_tertiary)
                        // The jobs panel passes no cwd: every prompt is a plain `$`.
                        .child("$"),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(p.alias_label_primary)
                        .whitespace_normal()
                        .child(line.to_string()),
                )
                .into_any_element()
        })
        .collect();

    let copy_label = if panel.copied {
        copy.t("terminal.copied")
    } else {
        copy.t("terminal.copy")
    };

    let banner = div()
        .flex()
        .items_start()
        .gap(px(12.0))
        // Pulled back across the card's gutter padding, then re-inset.
        .ml(px(-geometry::GUTTER))
        .pl(px(geometry::GUTTER))
        .pr(px(14.0))
        .py(px(9.0))
        .max_h(px(150.0))
        .when(body, |el| {
            el.border_b(px(geometry::BORDER))
                .border_color(p.alias_border_l2)
        })
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .flex_1()
                .font_family(code_family.clone())
                .text_size(px(font_size))
                .children(prompt_rows),
        )
        // `copyText` is supplied, so the control renders before any output exists.
        .child(
            div()
                .id("terminal-copy")
                .flex_none()
                .line_height(px(geometry::LINE_HEIGHT))
                .text_size(px(13.0))
                .text_color(p.alias_label_secondary)
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    on_copy(window, cx);
                })
                .child(copy_label),
        );

    let mut card = div()
        .relative()
        .pl(px(geometry::GUTTER))
        .text_color(p.alias_label_primary)
        .bg(p.alias_markdown_code_block)
        .rounded(px(radius::LG))
        .border(px(geometry::BORDER))
        .border_color(p.alias_border_l1)
        .overflow_hidden()
        .child(banner);

    if body {
        if empty {
            card = card.child(
                div()
                    .pt(px(12.0))
                    .pr(px(14.0))
                    .pb(px(12.0))
                    .font_family(code_family.clone())
                    .text_size(px(font_size))
                    .line_height(px(geometry::LINE_HEIGHT))
                    .text_color(p.alias_label_tertiary)
                    .child(copy.t("terminal.noOutput")),
            );
        } else {
            let rows: Vec<_> = lines
                .iter()
                .map(|line| {
                    div()
                        .min_h(px(geometry::LINE_HEIGHT))
                        .line_height(px(geometry::LINE_HEIGHT))
                        .whitespace_normal()
                        .child(styled_line(line, &p))
                        .into_any_element()
                })
                .collect();
            card = card.child(
                div()
                    .id("terminal-output")
                    .max_h(px(geometry::OUTPUT_MAX_HEIGHT))
                    .pt(px(12.0))
                    .pr(px(14.0))
                    .pb(px(12.0))
                    .font_family(code_family)
                    .text_size(px(font_size))
                    .overflow_y_scroll()
                    .track_scroll(&panel.scroll)
                    .children(rows),
            );
        }
    }

    div()
        .mt(px(geometry::MARGIN_TOP))
        .mx(px(geometry::MARGIN_X))
        .mb(px(geometry::MARGIN_BOTTOM))
        .child(card)
}

/// Write the copy payload to the clipboard (`writeClipboard` in the oracle;
/// GPUI's write is synchronous fire-and-forget, so the success feedback
/// engages immediately).
pub fn write_copy_payload(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_terminator_drops_no_real_line() {
        assert_eq!(visible_lines("a\n").len(), 1);
        assert_eq!(visible_lines("a\n\n").len(), 2);
        assert_eq!(visible_lines("").len(), 1);
        assert!(lines_empty(&visible_lines("")));
        assert!(lines_empty(&visible_lines("\u{1b}[0m")));
        assert!(!lines_empty(&visible_lines("x")));
    }
}
