use std::{rc::Rc, time::Instant};

use dsh_prelude::serde_json;
use dsh_ui_prelude::{
    ActiveTheme, Elevation, FocusRing,
    components::scroll_area,
    gpui::{
        App, ClickEvent, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement,
        ParentElement, Render, Rgba, ScrollHandle, StatefulInteractiveElement, Styled, Window, div,
        prelude::FluentBuilder, px,
    },
    icon,
    locale::Catalog,
    metrics::{motion, radius},
};

use super::locales::{SkillKey, message};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SkillState {
    Preparing,
    Running,
    Ok,
    Error,
    Stopped,
}

/// Text blocks are retained verbatim. The generic tool adapter supplies indent-2 JSON for other blocks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResultBlock {
    Text(String),
    StructuredJson(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolError {
    pub name: String,
    pub code: String,
}

/// The keyed ToolView payload. Settled arguments come from the paired call, never from the live catalog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SkillCall {
    Preparing,
    Started {
        call_id: String,
        args_raw: Option<String>,
    },
    Settled {
        call_id: String,
        args_raw: Option<String>,
        is_error: bool,
        error: Option<ToolError>,
        content: Vec<ResultBlock>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowModel {
    pub state: SkillState,
    pub name: String,
    pub output: Option<String>,
    pub error_summary: Option<String>,
}

fn first_line(text: &str) -> &str {
    text.split_once('\n').map_or(text, |(first, _)| first)
}

fn skill_name(args: &str, call_id: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(args) {
        if let Some(name) = parsed
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
        {
            return first_line(name).into();
        }
    }
    if args.is_empty() {
        call_id.into()
    } else {
        first_line(args).into()
    }
}

impl SkillCall {
    /// Derive the replay-stable display solely from this tool slice.
    pub fn model(&self) -> RowModel {
        let (state, name, output) = match self {
            Self::Preparing => (SkillState::Preparing, String::new(), None),
            Self::Started { call_id, args_raw } => (
                SkillState::Running,
                skill_name(args_raw.as_deref().unwrap_or(""), call_id),
                None,
            ),
            Self::Settled {
                call_id,
                args_raw,
                is_error,
                error,
                content,
            } => {
                let state = if error
                    .as_ref()
                    .is_some_and(|error| error.code == "interrupted")
                {
                    SkillState::Stopped
                } else if *is_error {
                    SkillState::Error
                } else {
                    SkillState::Ok
                };
                let output = if content.is_empty() {
                    error.as_ref().map(|e| format!("{}: {}", e.name, e.code))
                } else {
                    let text = content
                        .iter()
                        .map(|part| match part {
                            ResultBlock::Text(s) | ResultBlock::StructuredJson(s) => s.as_str(),
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    (!text.is_empty()).then_some(text)
                };
                (
                    state,
                    skill_name(args_raw.as_deref().unwrap_or(""), call_id),
                    output,
                )
            }
        };
        let error_summary = (state == SkillState::Error)
            .then(|| output.as_deref().map(first_line).map(str::to_owned))
            .flatten();
        RowModel {
            state,
            name,
            output,
            error_summary,
        }
    }
}

impl RowModel {
    /// Non-visual status text to attach to the accessible row, when applicable.
    pub fn status_key(&self) -> Option<SkillKey> {
        match self.state {
            SkillState::Preparing => Some(SkillKey::Preparing),
            SkillState::Running => Some(SkillKey::Running),
            SkillState::Error => Some(SkillKey::Failed),
            _ => None,
        }
    }
}

pub type Inspect = Rc<dyn Fn(&mut Window, &mut App)>;

/// Native per-call disclosure. Keep the Entity keyed by the durable call identity.
pub struct SkillRow {
    model: RowModel,
    inspect: Option<Inspect>,
    disclosure: FocusHandle,
    inspect_focus: FocusHandle,
    scroll: ScrollHandle,
    expanded: bool,
    hovered: Hover,
    reduced_motion: bool,
    hover_available: bool,
    shimmer_since: Option<Instant>,
}

struct Hover {
    start: Instant,
    from: f32,
    over: bool,
}

impl Hover {
    fn value(&self, now: Instant, reduced: bool) -> f32 {
        let to = f32::from(u8::from(self.over));
        if reduced {
            return to;
        }
        let t = now.duration_since(self.start).as_secs_f32() / motion::FAST.as_secs_f32();
        self.from + (to - self.from) * motion::cubic_bezier((0.25, 0.1, 0.25, 1.), t)
    }

    fn set(&mut self, over: bool, reduced: bool) {
        let now = Instant::now();
        self.from = self.value(now, reduced);
        self.start = now;
        self.over = over;
    }
}

fn mix(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let channel = |a: f32, b: f32| a + (b - a) * t;
    Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: channel(from.a, to.a),
    }
}

fn shimmering(state: SkillState) -> bool {
    matches!(state, SkillState::Preparing | SkillState::Running)
}

impl SkillRow {
    pub fn new(call: &SkillCall, inspect: Option<Inspect>, cx: &mut Context<Self>) -> Self {
        let model = call.model();
        let now = Instant::now();
        Self {
            shimmer_since: shimmering(model.state).then_some(now),
            model,
            inspect,
            disclosure: cx.focus_handle(),
            inspect_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            expanded: false,
            hovered: Hover {
                start: now,
                from: 0.,
                over: false,
            },
            reduced_motion: false,
            hover_available: true,
        }
    }

    /// Update the durable payload without replacing a started row's disclosure state.
    pub fn update(&mut self, call: &SkillCall, inspect: Option<Inspect>, cx: &mut Context<Self>) {
        let next = call.model();
        if next.state != self.model.state {
            self.shimmer_since = shimmering(next.state).then(Instant::now);
        }
        if self.model.output.is_some() && (!self.expanded || next.output.is_none()) {
            self.scroll = ScrollHandle::new();
        }
        self.model = next;
        self.inspect = inspect;
        cx.notify();
    }

    /// Supply shell-resolved motion and pointer capabilities.
    pub fn set_environment(
        &mut self,
        reduced_motion: bool,
        hover_available: bool,
        cx: &mut Context<Self>,
    ) {
        self.reduced_motion = reduced_motion;
        self.hover_available = hover_available;
        cx.notify();
    }

    pub fn model(&self) -> &RowModel {
        &self.model
    }

    pub fn is_open(&self) -> bool {
        self.expanded && self.model.output.is_some()
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.model.output.is_some() {
            self.expanded = !self.expanded;
            if !self.expanded {
                self.scroll = ScrollHandle::new();
            }
            cx.notify();
        }
    }
}

impl Render for SkillRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let hover = if self.hover_available {
            self.hovered.value(now, self.reduced_motion)
        } else {
            0.
        };
        let theme = cx.theme();
        let p = theme.palette;
        let ty = &theme.typography;
        let locale = cx.global::<Catalog>().locale();
        let t = |key| message(locale, key);
        let row_height = 24. + ty.delta();
        let icon_size = 14. + ty.delta();
        let open = self.is_open();
        let expandable = self.model.output.is_some();
        let preparing = self.model.state == SkillState::Preparing;
        let ink = mix(p.alias_label_tertiary, p.alias_label_secondary, hover);
        let error = p.alias_state_error_primary;
        let (summary, summary_ink) = match self.model.state {
            SkillState::Stopped => (t(SkillKey::Stopped), p.alias_state_warn_label),
            SkillState::Error => (
                self.model
                    .error_summary
                    .as_deref()
                    .unwrap_or(&self.model.name),
                error,
            ),
            _ => (&*self.model.name, ink),
        };
        let sweep = self
            .shimmer_since
            .filter(|_| !self.reduced_motion)
            .and_then(|start| {
                let elapsed = now.duration_since(start).as_secs_f32();
                window.request_animation_frame();
                (elapsed >= 0.3).then(|| {
                    let step = (((elapsed - 0.3) % 1.5) * 32.).floor();
                    step / 16. - 1.
                })
            });
        if !self.reduced_motion
            && self.hover_available
            && now.duration_since(self.hovered.start) < motion::FAST
        {
            window.request_animation_frame();
        }
        let shimmer = |color, position: f32| {
            let strength = sweep.map_or(0., |x| {
                ((0.5 - (x + 0.5 - position).abs()) / 0.4).clamp(0., 1.)
            });
            mix(color, p.alias_label_shimmer, strength)
        };
        let glyph = |name| icon(name).size(icon_size).color(ink);
        let mut row = div()
            .id("skill-summary")
            .flex()
            .items_center()
            .min_w_0()
            .h(px(row_height))
            .overflow_hidden()
            .font_family(ty.text_family.clone())
            .text_size(px(ty.secondary_size()))
            .line_height(px(row_height))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.hovered.set(*over, this.reduced_motion);
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(16. + ty.delta()))
                    .mr(px(6.))
                    .child(
                        div()
                            .opacity(if open {
                                0.
                            } else if expandable {
                                1. - hover
                            } else {
                                1.
                            })
                            .child(glyph("skill-outline")),
                    )
                    .when(expandable, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(if open { 1. } else { hover })
                                .child(glyph("chevron-down-outline")),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(shimmer(ink, if preparing { 0.5 } else { 0.2 }))
                    .child(t(SkillKey::Title)),
            );
        if !preparing {
            row = row
                .child(
                    div()
                        .flex_none()
                        .size(px(2.))
                        .rounded(px(1.))
                        .mx(px(8.))
                        .bg(shimmer(p.alias_label_caption, 0.45)),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(shimmer(summary_ink, 0.72))
                        .child(summary.to_owned()),
                );
        }
        if expandable {
            row = row
                .track_focus(&self.disclosure)
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if !event.is_keyboard() {
                        this.toggle(cx);
                    }
                }))
                .on_key_down(cx.listener(
                    |this, event: &dsh_ui_prelude::gpui::KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.toggle(cx);
                        }
                    },
                ));
        }
        let mut card = div()
            .id("skill-card")
            .group("skill-card")
            .flex()
            .flex_col()
            .child(row);
        if let Some(output) = self.model.output.as_ref().filter(|_| open) {
            let header = div()
                .flex_none()
                .px(px(12.))
                .py(px(8.))
                .border_b(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_markdown_code_block_banner)
                .font_family(ty.text_family.clone())
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(p.alias_label_caption)
                .child(t(SkillKey::Instructions).to_uppercase());
            let body = div()
                .pt(px(10.))
                .pb(px(12.))
                .px(px(12.))
                .font_family(ty.code_family.clone())
                .text_size(px(ty.code_font_size))
                .line_height(px(16. + ty.code_font_size - 11.))
                .text_color(if self.model.state == SkillState::Error {
                    error
                } else {
                    p.alias_label_secondary
                })
                .child(output.clone());
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(px(260.))
                    .overflow_hidden()
                    .ml(px(4.))
                    .my(px(4.))
                    .border(px(0.5))
                    .border_color(p.alias_border_l1)
                    .rounded(px(radius::LG))
                    .bg(p.alias_markdown_code_block)
                    .child(header)
                    .child(
                        scroll_area("instructions-scroll", &self.scroll, Elevation::L1, body, cx)
                            .on_scroll_wheel(|_, window, _| window.refresh()),
                    ),
            );
            if let Some(inspect) = self.inspect.clone() {
                let button = div()
                    .id("inspect")
                    .track_focus(&self.inspect_focus)
                    .tab_index(0)
                    .focus_ring(cx)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .ml(px(4.))
                    .mt(px(4.))
                    .mb(px(2.))
                    .px(px(8.))
                    .py(px(2.))
                    .border(px(0.5))
                    .border_color(p.alias_border_l4)
                    .rounded_full()
                    .bg(p.alias_bg_base)
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(p.alias_label_secondary)
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(p.alias_interactive_bg_hover_solid)
                            .text_color(p.alias_label_primary)
                    })
                    .child(icon("inspect-outline").color(p.alias_label_secondary))
                    .child(t(SkillKey::Inspect))
                    .on_click(move |_, window, cx| inspect(window, cx));
                card = card.child(div().flex().child(if self.hover_available {
                    button
                        .opacity(0.)
                        .group_hover("skill-card", |s| s.opacity(1.))
                        .focus(|s| s.opacity(1.))
                } else {
                    button
                }));
            }
        }
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_recorded_args_and_keeps_complete_error_output() {
        let result = SkillCall::Settled {
            call_id: "id".into(),
            args_raw: Some(r#"{"name":"runner\nsecond"}"#.into()),
            is_error: true,
            error: None,
            content: vec![
                ResultBlock::Text("Heading\nDetails".into()),
                ResultBlock::StructuredJson("{\n  \"type\": \"image\"\n}".into()),
            ],
        }
        .model();
        assert_eq!(result.name, "runner");
        assert_eq!(result.error_summary.as_deref(), Some("Heading"));
        assert_eq!(
            result.output.as_deref(),
            Some("Heading\nDetails\n{\n  \"type\": \"image\"\n}")
        );
    }

    #[test]
    fn interruption_precedes_error_and_empty_content_uses_durable_error() {
        let result = SkillCall::Settled {
            call_id: "id".into(),
            args_raw: None,
            is_error: true,
            error: Some(ToolError {
                name: "AbortError".into(),
                code: "interrupted".into(),
            }),
            content: vec![],
        }
        .model();
        assert_eq!(result.state, SkillState::Stopped);
        assert_eq!(result.name, "id");
        assert_eq!(result.error_summary, None);
        assert_eq!(result.output.as_deref(), Some("AbortError: interrupted"));
        assert_eq!(
            SkillCall::Started {
                call_id: "id".into(),
                args_raw: Some("{\n".into())
            }
            .model()
            .name,
            "{"
        );
    }
}
