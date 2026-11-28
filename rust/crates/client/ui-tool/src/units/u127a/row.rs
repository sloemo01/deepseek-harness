//! Native GPUI tool summary disclosure. The presenter owns layout and
//! interaction chrome; localized copy is supplied by its conversation owner.

use std::{rc::Rc, time::Instant};

use dsh_ui_prelude::{
    ActiveTheme, Elevation, FocusRing,
    components::scroll_area,
    gpui::{
        App, ClickEvent, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
        ParentElement, Render, Rgba, ScrollHandle, StatefulInteractiveElement, Styled, Window, div,
        prelude::FluentBuilder, px,
    },
    icon,
    metrics::{motion, radius},
};

use super::{ToolRowModel, ToolRowState, ToolRowVariant, format_tool_body};

/// Localized labels required by the row chrome. These are intentionally not
/// invented here: conversation owns the dictionary seat.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolRowLabels {
    /// Generic input section label.
    pub input: String,
    /// Generic output section label.
    pub output: String,
    /// Running accessibility label.
    pub running: String,
    /// Failed accessibility label.
    pub failed: String,
    /// Preparing accessibility label.
    pub preparing: String,
    /// Stopped/interrupted label.
    pub stopped: String,
    /// Inspect trajectory affordance.
    pub inspect: String,
}

impl ToolRowLabels {
    /// English labels for host tests and shell integrations before locale
    /// wiring is attached. Production conversation passes locale-owned strings.
    pub fn english() -> Self {
        Self {
            input: "Input".into(),
            output: "Output".into(),
            running: "Running".into(),
            failed: "Failed".into(),
            preparing: "Preparing".into(),
            stopped: "Interrupted".into(),
            inspect: "Inspect".into(),
        }
    }
}

/// Jump-to-trajectory callback.
pub type InspectTool = Rc<dyn Fn(&mut Window, &mut App)>;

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

fn shimmering(state: ToolRowState) -> bool {
    matches!(state, ToolRowState::Preparing | ToolRowState::Running)
}

fn icon_for_variant(variant: ToolRowVariant) -> &'static str {
    match variant {
        ToolRowVariant::Search => "search-outline",
        ToolRowVariant::Read => "file-text-outline",
        ToolRowVariant::Bash => "terminal-outline",
        ToolRowVariant::Write => "file-add-outline",
        ToolRowVariant::Edit => "edit-outline",
        ToolRowVariant::Code => "code-outline",
        ToolRowVariant::Others => "wrench-outline",
    }
}

/// Per-call disclosure entity. Keep entities keyed by durable call identity so
/// expansion survives rerenders but is reset for a distinct call.
pub struct ToolRow {
    model: ToolRowModel,
    tool_name: String,
    title: String,
    labels: ToolRowLabels,
    inspect: Option<InspectTool>,
    disclosure: FocusHandle,
    inspect_focus: FocusHandle,
    scroll: ScrollHandle,
    expanded: bool,
    hovered: Hover,
    reduced_motion: bool,
    hover_available: bool,
    shimmer_since: Option<Instant>,
}

impl ToolRow {
    /// Create a native row.
    pub fn new(
        model: ToolRowModel,
        tool_name: impl Into<String>,
        title: impl Into<String>,
        labels: ToolRowLabels,
        inspect: Option<InspectTool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = Instant::now();
        Self {
            shimmer_since: shimmering(model.state).then_some(now),
            model,
            tool_name: tool_name.into(),
            title: title.into(),
            labels,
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

    /// Replace call data without replacing disclosure state.
    pub fn update(&mut self, model: ToolRowModel, cx: &mut Context<Self>) {
        if model.state != self.model.state {
            self.shimmer_since = shimmering(model.state).then(Instant::now);
        }
        if self.expanded && !self.expandable() {
            self.expanded = false;
            self.scroll = ScrollHandle::new();
        }
        self.model = model;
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

    /// Whether an expanded body is present.
    pub fn is_open(&self) -> bool {
        self.expanded && self.expandable()
    }

    fn expandable(&self) -> bool {
        self.model.state != ToolRowState::Preparing
            && (self.model.body_raw.is_some() || self.model.output.is_some())
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.expandable() {
            self.expanded = !self.expanded;
            if !self.expanded {
                self.scroll = ScrollHandle::new();
            }
            cx.notify();
        }
    }

    fn status_text(&self) -> Option<&str> {
        match self.model.state {
            ToolRowState::Preparing => Some(&self.labels.preparing),
            ToolRowState::Running => Some(&self.labels.running),
            ToolRowState::Error => Some(&self.labels.failed),
            ToolRowState::Stopped => Some(&self.labels.stopped),
            ToolRowState::Ok => None,
        }
    }

    fn body_text(&self) -> Option<String> {
        self.model
            .body_raw
            .as_deref()
            .and_then(|raw| format_tool_body(self.model.variant, raw))
    }
}

impl Render for ToolRow {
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
        let row_height = 24. + ty.delta();
        let icon_size = 14. + ty.delta();
        let open = self.is_open();
        let expandable = self.expandable();
        let preparing = self.model.state == ToolRowState::Preparing;
        let ink = mix(p.alias_label_tertiary, p.alias_label_secondary, hover);
        let error = p.alias_state_error_primary;
        let (summary, summary_ink) = match self.model.state {
            ToolRowState::Stopped => (self.labels.stopped.as_str(), p.alias_state_warn_label),
            ToolRowState::Error => (
                self.model
                    .error_summary
                    .as_deref()
                    .unwrap_or(self.model.summary.as_str()),
                error,
            ),
            _ => (self.model.summary.as_str(), ink),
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
        let title_weight = if self.tool_name.starts_with("cordis_") {
            gpui_font_weight_medium()
        } else {
            gpui_font_weight_normal()
        };
        let mut row = div()
            .id("tool-summary")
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
                            .child(glyph(icon_for_variant(self.model.variant))),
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
                    .font_weight(title_weight)
                    .text_color(shimmer(ink, if preparing { 0.5 } else { 0.2 }))
                    .child(self.title.clone()),
            );
        if !preparing && !summary.is_empty() {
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
        if let Some(status) = self.status_text() {
            row = row.child(
                div()
                    .absolute()
                    .size(px(1.))
                    .overflow_hidden()
                    .child(status.to_owned()),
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
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle(cx);
                    }
                }));
        }

        let mut card = div()
            .id("tool-card")
            .group("tool-card")
            .flex()
            .flex_col()
            .child(row);
        if open {
            let input = self.body_text();
            let output = self.model.output.clone();
            let border = p.alias_border_l1;
            let divider = p.alias_border_l2;
            let bg = p.alias_markdown_code_block;
            let caption = p.alias_label_caption;
            let text_color = p.alias_label_secondary;
            let section = |label: String, text: String, is_error: bool| {
                div()
                    .grid()
                    .grid_cols(2)
                    .items_baseline()
                    .gap_x(px(14.))
                    .px(px(16.))
                    .py(px(12.))
                    .max_h(px(150.))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_none()
                            .text_color(caption)
                            .child(label.to_uppercase()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_color(if is_error { error } else { text_color })
                            .child(text),
                    )
            };
            let mut io = div()
                .flex()
                .flex_col()
                .ml(px(4.))
                .my(px(4.))
                .border(px(0.5))
                .border_color(border)
                .rounded(px(radius::LG))
                .bg(bg)
                .font_family(ty.code_family.clone())
                .text_size(px(ty.code_font_size))
                .line_height(px(16. + ty.code_font_size - 11.));
            if let Some(input_text) = input.clone() {
                io = io.child(section(self.labels.input.clone(), input_text, false));
            }
            if input.is_some() && output.is_some() {
                io = io.child(div().h(px(0.5)).bg(divider));
            }
            if let Some(output) = output {
                io = io.child(section(
                    self.labels.output.clone(),
                    output,
                    self.model.state == ToolRowState::Error,
                ));
            }
            card = card.child(
                div().max_h(px(260.)).overflow_hidden().child(
                    scroll_area("tool-body-scroll", &self.scroll, Elevation::L1, io, cx)
                        .on_scroll_wheel(|_, window, _| window.refresh()),
                ),
            );
            if let Some(inspect) = self.inspect.clone() {
                let button = div()
                    .id("inspect-tool")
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
                    .child(self.labels.inspect.clone())
                    .on_click(move |_, window, cx| inspect(window, cx));
                card = card.child(div().flex().child(if self.hover_available {
                    button
                        .opacity(0.)
                        .group_hover("tool-card", |s| s.opacity(1.))
                        .focus(|s| s.opacity(1.))
                } else {
                    button
                }));
            }
        }
        card
    }
}

fn gpui_font_weight_medium() -> dsh_ui_prelude::gpui::FontWeight {
    dsh_ui_prelude::gpui::FontWeight::MEDIUM
}

fn gpui_font_weight_normal() -> dsh_ui_prelude::gpui::FontWeight {
    dsh_ui_prelude::gpui::FontWeight::NORMAL
}
