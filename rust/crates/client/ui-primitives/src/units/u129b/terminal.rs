//! Native terminal command surface: model parity plus GPUI presentation.

use std::{rc::Rc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        self, Animation, AnimationExt, AnyElement, App, ClipboardItem, Context, FontStyle,
        FontWeight, HighlightStyle, Hsla, Render, SharedString, StrikethroughStyle, StyledText,
        Timer, Transformation, UnderlineStyle, Window, prelude::*, px, radians,
    },
    metrics::radius,
};

use super::ansi::{AnsiLine, AnsiStyle, parse_ansi_lines};

/// Output lines shown before the height cap collapses the middle.
pub const DEFAULT_TERMINAL_MAX_LINES: f64 = 16.0;
const TERMINAL_LINE_HEIGHT: f32 = 22.0;
const TERMINAL_GUTTER: f32 = 30.0;
const COPY_FEEDBACK_MS: u64 = 1_000;

/// Display copy for the terminal surface; owners pass localized labels.
#[derive(Clone)]
pub struct TerminalBlockLabels {
    pub command_line: Rc<dyn Fn(usize) -> String>,
    pub signal: Rc<dyn Fn(String) -> String>,
    pub exit_code: Rc<dyn Fn(f64) -> String>,
    pub no_exit_code: String,
    pub running: String,
    pub failed: String,
    pub done: String,
    pub copy: String,
    pub copied: String,
    pub no_output: String,
    pub collapse_aria: String,
    pub collapse: String,
    pub expand_aria: Rc<dyn Fn(usize) -> String>,
    pub expand: Rc<dyn Fn(usize) -> String>,
}

/// Inputs of the terminal block, mirroring the TypeScript props.
#[derive(Clone)]
pub struct TerminalBlockProps {
    pub command: String,
    pub cwd: Option<String>,
    pub home: Option<String>,
    pub output: Option<String>,
    /// `Some(None)` is the TypeScript `exitCode: null` state: settled without one.
    pub exit_code: Option<Option<f64>>,
    pub signal: Option<String>,
    pub running: bool,
    pub background: bool,
    pub max_lines: Option<f64>,
    pub copy_text: Option<String>,
    pub run_state_dot: bool,
    pub labels: TerminalBlockLabels,
}

/// The three run states reachable through a terminal card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalRunState {
    Ongoing,
    Error,
    Done,
}

/// Dot state and text label, since the dot itself is aria-hidden in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRunStatus {
    pub state: TerminalRunState,
    pub label: String,
}

/// Prompt label for a working directory.
pub fn prompt_label(cwd: &str, home: Option<&str>) -> String {
    let trimmed = cwd.trim_end_matches(|char| char == '/' || char == '\\');
    if home.is_some_and(|home| trimmed == home.trim_end_matches(|char| char == '/' || char == '\\'))
    {
        return "~".into();
    }
    let segment = trimmed
        .rsplit(|char| char == '/' || char == '\\')
        .next()
        .filter(|segment| !segment.is_empty());
    segment.unwrap_or(cwd).to_string()
}

/// Status pill text for a settled command, or `None` for a clean exit.
pub fn status_text(
    exit_code: Option<Option<f64>>,
    signal: Option<&str>,
    labels: &TerminalBlockLabels,
) -> Option<String> {
    if let Some(signal) = signal {
        return Some((labels.signal)(signal.to_string()));
    }
    match exit_code {
        Some(None) => Some(labels.no_exit_code.clone()),
        Some(Some(code)) if code != 0.0 => Some((labels.exit_code)(code)),
        _ => None,
    }
}

/// Run-state indicator for the command.
pub fn run_state(
    running: bool,
    exit_code: Option<Option<f64>>,
    signal: Option<&str>,
    labels: &TerminalBlockLabels,
) -> TerminalRunStatus {
    if running {
        return TerminalRunStatus {
            state: TerminalRunState::Ongoing,
            label: labels.running.clone(),
        };
    }
    if status_text(exit_code, signal, labels).is_some() {
        return TerminalRunStatus {
            state: TerminalRunState::Error,
            label: labels.failed.clone(),
        };
    }
    TerminalRunStatus {
        state: TerminalRunState::Done,
        label: labels.done.clone(),
    }
}

/// `TerminalBlock`'s parsed-line rule: a trailing newline terminator is not an extra blank line.
pub fn visible_terminal_lines(text: &str) -> Vec<AnsiLine> {
    let parsed = parse_ansi_lines(text);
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

/// Whether parsed lines carry visible output (`span.text.trim() !== ''`).
pub fn terminal_lines_empty(lines: &[AnsiLine]) -> bool {
    lines
        .iter()
        .all(|line| line.iter().all(|span| span.text.trim().is_empty()))
}

/// The head/tail split metrics for a capped list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadTailCap {
    pub hidden: f64,
    pub capped: bool,
    pub head_lines: f64,
    pub tail_lines: f64,
}

/// Pure arithmetic from `head-tail-cap.ts`.
pub fn head_tail_cap(total: usize, max_lines: f64, expanded: bool) -> HeadTailCap {
    let hidden = total as f64 - max_lines;
    let head_lines = (max_lines / 2.0).ceil();
    HeadTailCap {
        hidden,
        capped: hidden > 0.0 && !expanded,
        head_lines,
        tail_lines: max_lines - head_lines,
    }
}

/// Derived presentation state shared by GPUI and future non-GPUI renderers.
#[derive(Clone)]
pub struct TerminalSnapshot {
    pub lines: Vec<AnsiLine>,
    pub empty: bool,
    pub status: Option<String>,
    pub state: TerminalRunStatus,
    pub show_state: bool,
    pub command_lines: Vec<String>,
    pub body: bool,
    pub cap: HeadTailCap,
}

/// Derive the complete terminal-block presentation state from its props.
pub fn terminal_snapshot(props: &TerminalBlockProps, expanded: bool) -> TerminalSnapshot {
    let text = props.output.as_deref().unwrap_or("");
    let lines = visible_terminal_lines(text);
    let empty = terminal_lines_empty(&lines);
    let status = if props.background {
        None
    } else {
        status_text(props.exit_code, props.signal.as_deref(), &props.labels)
    };
    let state = run_state(
        props.running,
        props.exit_code,
        props.signal.as_deref(),
        &props.labels,
    );
    let show_state = props.run_state_dot && (!props.background || props.running);
    let command_body = props.command.strip_suffix('\n').unwrap_or(&props.command);
    let command_lines = command_body
        .split('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();
    let max_lines = props.max_lines.unwrap_or(DEFAULT_TERMINAL_MAX_LINES);
    let cap = head_tail_cap(lines.len(), max_lines, expanded);
    let body = !props.background && (!props.running || !empty);
    TerminalSnapshot {
        lines,
        empty,
        status,
        state,
        show_state,
        command_lines,
        body,
        cap,
    }
}

fn token_color(token: &str, cx: &App) -> Option<Hsla> {
    let p = cx.theme().palette;
    Some(
        match token {
            "var(--dsw-alias-label-primary)" => p.alias_label_primary,
            "var(--dsw-alias-label-tertiary)" => p.alias_label_tertiary,
            "var(--dsw-alias-state-error-primary)" => p.alias_state_error_primary,
            "var(--dsw-alias-state-error-secondary)" => p.alias_state_error_secondary,
            "var(--dsw-alias-state-success-primary)" => p.alias_state_success_primary,
            "var(--dsw-alias-state-success-secondary)" => p.alias_state_success_secondary,
            "var(--dsw-alias-state-warn-primary)" => p.alias_state_warn_primary,
            "var(--dsw-alias-state-warn-secondary)" => p.alias_state_warn_secondary,
            "var(--dsw-alias-state-business-primary)" => p.alias_state_business_primary,
            "var(--dsw-static-blue-400)" => p.static_blue_400,
            "var(--dsw-static-blue-500)" => p.static_blue_500,
            "var(--dsw-static-blue-600)" => p.static_blue_600,
            _ => return None,
        }
        .into(),
    )
}

fn parse_rgb(value: &str) -> Option<Hsla> {
    let inner = value.strip_prefix("rgb(")?.strip_suffix(')')?;
    let parts = inner
        .split(',')
        .map(|part| part.trim().parse::<u8>().ok())
        .collect::<Option<Vec<u8>>>();
    let [r, g, b] = parts?.try_into().ok()?;
    Some(
        gpui::Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
        .into(),
    )
}

fn ansi_color(value: &str, cx: &App) -> Hsla {
    token_color(value, cx)
        .or_else(|| parse_rgb(value))
        .unwrap_or_else(|| cx.theme().palette.alias_label_primary.into())
}

fn highlight(style: &AnsiStyle, cx: &App) -> HighlightStyle {
    let hidden = style.visibility.as_deref() == Some("hidden");
    let transparent = gpui::transparent_black();
    HighlightStyle {
        color: style.color.as_deref().map(|color| {
            if hidden {
                transparent.into()
            } else {
                ansi_color(color, cx)
            }
        }),
        font_weight: style.font_weight.map(|_| FontWeight::BOLD),
        font_style: style
            .font_style
            .as_deref()
            .filter(|style| *style == "italic")
            .map(|_| FontStyle::Italic),
        background_color: style.background_color.as_deref().map(|color| {
            if hidden {
                transparent.into()
            } else {
                ansi_color(color, cx)
            }
        }),
        underline: (style.text_decoration.as_deref() == Some("underline")).then_some(
            UnderlineStyle {
                thickness: px(1.0),
                ..Default::default()
            },
        ),
        strikethrough: (style.text_decoration.as_deref() == Some("line-through")).then_some(
            StrikethroughStyle {
                thickness: px(1.0),
                ..Default::default()
            },
        ),
        fade_out: style.opacity.filter(|opacity| *opacity < 1.0),
    }
}

/// Render one parsed output line as styled text, preserving run boundaries.
pub fn styled_terminal_line(line: &AnsiLine, cx: &App) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in line {
        let start = text.len();
        text.push_str(&span.text);
        if let Some(style) = &span.style {
            if start < text.len() {
                highlights.push((start..text.len(), highlight(style, cx)));
            }
        }
    }
    StyledText::new(SharedString::from(text)).with_highlights(highlights)
}

fn state_dot(state: TerminalRunState, id: impl Into<gpui::ElementId>, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let color: Hsla = match state {
        TerminalRunState::Done => p.alias_state_success_primary.into(),
        TerminalRunState::Error => p.alias_state_error_primary.into(),
        TerminalRunState::Ongoing => p.alias_label_tertiary.into(),
    };
    if state == TerminalRunState::Ongoing {
        return gpui::svg()
            .path(dsh_ui_prelude::icons::icon_asset_path(
                "loading-outline",
                dsh_ui_prelude::icons::IconWeight::Regular,
            ))
            .size(px(14.0))
            .text_color(color)
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1500)).repeat(),
                |image, progress| {
                    image.with_transformation(Transformation::rotate(radians(
                        progress * std::f32::consts::TAU,
                    )))
                },
            )
            .into_any_element();
    }
    div()
        .id(id)
        .flex_none()
        .size(px(10.0))
        .child(div().absolute().inset(px(2.0)).rounded_full().bg(color))
        .into_any_element()
}

/// GPUI terminal block. The visual geometry follows `TerminalBlock.module.css`;
/// interaction state (expansion and copy feedback) is native rather than DOM-local.
pub struct TerminalBlockView {
    props: TerminalBlockProps,
    expanded: bool,
    copied: bool,
    copy_generation: u64,
}

impl TerminalBlockView {
    pub fn new(props: TerminalBlockProps) -> Self {
        Self {
            props,
            expanded: false,
            copied: false,
            copy_generation: 0,
        }
    }

    pub fn props(&self) -> &TerminalBlockProps {
        &self.props
    }

    pub fn set_props(&mut self, props: TerminalBlockProps, cx: &mut Context<Self>) {
        self.props = props;
        cx.notify();
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn copied(&self) -> bool {
        self.copied
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.copied {
            return;
        }
        let text = self
            .props
            .copy_text
            .clone()
            .unwrap_or_else(|| self.props.output.clone().unwrap_or_default());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = true;
        self.copy_generation = self.copy_generation.wrapping_add(1);
        let generation = self.copy_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(COPY_FEEDBACK_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_generation == generation {
                    this.copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for TerminalBlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let typography = cx.theme().typography.clone();
        let snapshot = terminal_snapshot(&self.props, self.expanded);
        let labels = self.props.labels.clone();
        let expanded = self.expanded;
        let show_state = snapshot.show_state;
        let state = snapshot.state.state;
        let command_rows = snapshot
            .command_lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let prompt = if index > 0 || self.props.cwd.is_none() {
                    "$".to_string()
                } else {
                    prompt_label(
                        self.props.cwd.as_deref().unwrap_or_default(),
                        self.props.home.as_deref(),
                    )
                };
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .min_w_0()
                    .line_height(px(TERMINAL_LINE_HEIGHT))
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.alias_label_tertiary)
                            .child(prompt),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(p.alias_label_primary)
                            .whitespace_nowrap()
                            .child(line.clone()),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let copy_visible = self.props.copy_text.is_some()
            || (!self.props.background && !self.props.running && !snapshot.empty);
        let copy_label = if self.copied {
            labels.copied.clone()
        } else {
            labels.copy.clone()
        };
        let mut header = div()
            .id("terminal-header-scroll")
            .flex()
            .items_start()
            .gap(px(12.0))
            .ml(px(-TERMINAL_GUTTER))
            .pl(px(TERMINAL_GUTTER))
            .pr(px(14.0))
            .py(px(9.0))
            .max_h(px(150.0))
            .overflow_y_scroll()
            .when(snapshot.body, |element| {
                element.border_b(px(0.5)).border_color(p.alias_border_l2)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .font_family(typography.code_family.clone())
                    .text_size(px(typography.code_font_size))
                    .children(command_rows),
            );
        if let Some(status) = snapshot.status.clone() {
            header = header.child(
                div()
                    .flex_none()
                    .h(px(TERMINAL_LINE_HEIGHT))
                    .px(px(8.0))
                    .rounded_full()
                    .text_size(px(13.0))
                    .line_height(px(TERMINAL_LINE_HEIGHT))
                    .text_color(p.alias_state_error_primary)
                    .child(status),
            );
        }
        if copy_visible {
            header = header.child(
                div()
                    .id("terminal-copy")
                    .flex_none()
                    .bg(p.alias_markdown_code_block)
                    .text_size(px(13.0))
                    .line_height(px(TERMINAL_LINE_HEIGHT))
                    .text_color(p.alias_label_secondary)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
                    .child(copy_label),
            );
        }

        let mut card = div()
            .relative()
            .my(px(16.0))
            .pl(px(TERMINAL_GUTTER))
            .text_color(p.alias_label_primary)
            .bg(p.alias_markdown_code_block)
            .rounded(px(radius::LG))
            .overflow_hidden()
            .child(header);

        if show_state {
            let size = if state == TerminalRunState::Ongoing {
                14.0
            } else {
                10.0
            };
            card = card.child(
                div()
                    .absolute()
                    .left(px(8.0))
                    .top(px(9.0 + TERMINAL_LINE_HEIGHT / 2.0 - size / 2.0))
                    .child(state_dot(state, "terminal-state-dot", cx)),
            );
        }

        if snapshot.body {
            if snapshot.empty {
                card = card.child(
                    div()
                        .id("terminal-body-scroll")
                        .pt(px(12.0))
                        .pr(px(14.0))
                        .pb(px(12.0))
                        .font_family(typography.code_family.clone())
                        .text_size(px(typography.code_font_size))
                        .line_height(px(TERMINAL_LINE_HEIGHT))
                        .text_color(p.alias_label_tertiary)
                        .child(labels.no_output.clone()),
                );
            } else {
                let render_rows = |rows: &[AnsiLine]| {
                    rows.iter()
                        .map(|line| {
                            div()
                                .min_h(px(TERMINAL_LINE_HEIGHT))
                                .line_height(px(TERMINAL_LINE_HEIGHT))
                                .whitespace_nowrap()
                                .child(styled_terminal_line(line, cx))
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                };
                let label_secondary: Hsla = p.alias_label_secondary.into();
                let visible = if snapshot.cap.capped {
                    let head = snapshot.cap.head_lines as usize;
                    let tail = snapshot.cap.tail_lines as usize;
                    let mut rows = render_rows(&snapshot.lines[..head.min(snapshot.lines.len())]);
                    let hidden = snapshot.cap.hidden.max(0.0) as usize;
                    rows.push(
                        div()
                            .id("terminal-expand")
                            .w_full()
                            .text_color(p.alias_label_tertiary)
                            .cursor_pointer()
                            .hover(move |style| style.text_color(label_secondary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.expanded = !this.expanded;
                                cx.notify();
                            }))
                            .child(if expanded {
                                labels.collapse.clone()
                            } else {
                                (labels.expand)(hidden)
                            })
                            .into_any_element(),
                    );
                    let start = snapshot.lines.len().saturating_sub(tail);
                    rows.extend(render_rows(&snapshot.lines[start..]));
                    rows
                } else {
                    render_rows(&snapshot.lines)
                };
                card = card.child(
                    div()
                        .id("terminal-body-scroll")
                        .pt(px(12.0))
                        .pr(px(14.0))
                        .pb(px(12.0))
                        .font_family(typography.code_family.clone())
                        .text_size(px(typography.code_font_size))
                        .overflow_x_scroll()
                        .overflow_y_scroll()
                        .children(visible),
                );
            }
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> TerminalBlockLabels {
        TerminalBlockLabels {
            command_line: Rc::new(|line| format!("Command line {line}")),
            signal: Rc::new(|signal| format!("Signal {signal}")),
            exit_code: Rc::new(|code| format!("Exit code {code}")),
            no_exit_code: "No exit code".into(),
            running: "Running".into(),
            failed: "Failed".into(),
            done: "Done".into(),
            copy: "Copy".into(),
            copied: "Copied".into(),
            no_output: "No output".into(),
            collapse_aria: "Collapse output".into(),
            collapse: "Collapse".into(),
            expand_aria: Rc::new(|hidden| format!("Show {hidden} hidden lines")),
            expand: Rc::new(|hidden| format!("Show {hidden} more")),
        }
    }

    #[test]
    fn prompt_label_uses_home_last_segment_and_fallback() {
        assert_eq!(prompt_label("/home/me", Some("/home/me")), "~");
        assert_eq!(
            prompt_label("/home/me/project/", Some("/home/me")),
            "project"
        );
        assert_eq!(prompt_label("C:\\work\\repo", None), "repo");
        assert_eq!(prompt_label("///", None), "///");
    }

    #[test]
    fn status_precedence_and_run_state_match_source() {
        let labels = labels();
        assert_eq!(
            status_text(Some(Some(2)), Some("SIGTERM"), &labels),
            Some("Signal SIGTERM".into())
        );
        assert_eq!(
            status_text(Some(None), None, &labels),
            Some("No exit code".into())
        );
        assert_eq!(
            status_text(Some(Some(2)), None, &labels),
            Some("Exit code 2".into())
        );
        assert_eq!(status_text(Some(Some(0.0)), None, &labels), None);
        assert_eq!(
            run_state(true, Some(Some(2.0)), None, &labels).state,
            TerminalRunState::Ongoing
        );
        assert_eq!(
            run_state(false, Some(Some(2.0)), None, &labels).state,
            TerminalRunState::Error
        );
        assert_eq!(
            run_state(false, Some(Some(0.0)), None, &labels).state,
            TerminalRunState::Done
        );
    }

    #[test]
    fn trailing_terminator_and_cap_match_source() {
        assert_eq!(visible_terminal_lines("a\n").len(), 1);
        assert_eq!(visible_terminal_lines("a\n\n").len(), 2);
        assert!(terminal_lines_empty(&visible_terminal_lines("\u{1b}[0m")));
        let cap = head_tail_cap(30, 16.0, false);
        assert_eq!(cap.hidden, 14.0);
        assert!(cap.capped);
        assert_eq!(cap.head_lines, 8.0);
        assert_eq!(cap.tail_lines, 8.0);
    }
}
