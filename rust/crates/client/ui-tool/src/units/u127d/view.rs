//! GPUI render adapters for the specialized row models.
//!
//! `SpecToolRow` is the additive fallback adapter over the already migrated
//! shared summary row. It preserves interaction, locale, streaming state, input
//! and output exactly for the generic portions. Typed rich card material remains
//! on [`ToolRowSpec`] for the shared card renderer seam owned by neighboring
//! migration units; the adapter never discards or reinterprets it.
//!
//! `BashToolRow` is the standalone keyed row from `bash-sample.tsx`, including
//! its disclosure, lifecycle status, exit capsule, terminal/generic body split,
//! keyboard shortcuts and Inspect pill.

use std::time::Instant;

use dsh_ui_prelude::{
    ActiveTheme, Elevation, FocusRing,
    components::scroll_area,
    gpui::{
        AppContext, ClickEvent, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
        KeyDownEvent, ParentElement, Render, Rgba, ScrollHandle, StatefulInteractiveElement,
        Styled, Window, div, prelude::FluentBuilder, px,
    },
    icon,
    metrics::{motion, radius},
};

use crate::units::u127a::row::{InspectTool, ToolRow, ToolRowLabels};
use crate::units::u127a::{ToolRowState, format_tool_body};

use super::rows::{BashRowModel, ToolRowSpec};

/// GPUI fallback adapter for a complete specialized row specification.
///
/// Construction in production should prefer the integrated rich-card renderer
/// when it is available. This adapter is intentionally narrow and additive: it
/// gives every spec a correct native generic row today while preserving all
/// typed material for integration, rather than duplicating another lane's card
/// implementation.
pub struct SpecToolRow {
    inner: Entity<ToolRow>,
    spec: ToolRowSpec,
}

impl SpecToolRow {
    /// Create the native row adapter.
    pub fn new(
        spec: ToolRowSpec,
        labels: ToolRowLabels,
        inspect: Option<InspectTool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut generic = spec.model.clone();
        generic.state = spec.state;
        generic.body_raw = spec.body_raw.clone();
        generic.output = spec.output.clone();
        generic.error_summary = spec.error_summary.clone();
        let inner = cx.new(|cx| {
            ToolRow::new(
                generic,
                spec.tool_name.clone(),
                spec.title.clone(),
                labels,
                inspect,
                cx,
            )
        });
        Self { inner, spec }
    }

    /// Replace the frozen call-derived spec while retaining disclosure state.
    pub fn update(&mut self, spec: ToolRowSpec, cx: &mut Context<Self>) {
        let mut generic = spec.model.clone();
        generic.state = spec.state;
        generic.body_raw = spec.body_raw.clone();
        generic.output = spec.output.clone();
        generic.error_summary = spec.error_summary.clone();
        self.inner.update(cx, |row, cx| row.update(generic, cx));
        self.spec = spec;
        cx.notify();
    }

    /// The complete typed spec, including unpainted rich card material.
    pub fn spec(&self) -> &ToolRowSpec {
        &self.spec
    }

    /// Supply shell-resolved motion and pointer capabilities.
    pub fn set_environment(
        &mut self,
        reduced_motion: bool,
        hover_available: bool,
        cx: &mut Context<Self>,
    ) {
        self.inner.update(cx, |row, cx| {
            row.set_environment(reduced_motion, hover_available, cx)
        });
    }
}

impl Render for SpecToolRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.inner.clone())
    }
}

#[derive(Clone, Copy)]
struct Hover {
    start: Instant,
    from: f32,
    over: bool,
}

impl Hover {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            from: 0.,
            over: false,
        }
    }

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

/// Standalone Bash conversation row. This is intentionally independent of the
/// shared generic row because the TypeScript sample owns its own terminal card
/// expansion geometry and exit capsule.
pub struct BashToolRow {
    model: BashRowModel,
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

impl BashToolRow {
    /// Create a row from the exact platform-neutral Bash derivation.
    pub fn new(
        model: BashRowModel,
        title: impl Into<String>,
        labels: ToolRowLabels,
        inspect: Option<InspectTool>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shimmer_since: shimmering(model.state).then(Instant::now),
            model,
            title: title.into(),
            labels,
            inspect,
            disclosure: cx.focus_handle(),
            inspect_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            expanded: false,
            hovered: Hover::new(),
            reduced_motion: false,
            hover_available: true,
        }
    }

    /// Replace call data without replacing disclosure state.
    pub fn update(&mut self, model: BashRowModel, cx: &mut Context<Self>) {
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

    /// Supply host-resolved motion/pointer media facts.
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

    /// Whether expansion is currently available.
    pub fn expandable(&self) -> bool {
        self.model.terminal.is_some() || self.model.generic_body
    }

    /// Whether the expanded body is open.
    pub fn is_open(&self) -> bool {
        self.expanded && self.expandable()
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

    fn body_input(&self) -> Option<String> {
        if self.model.generic_body {
            self.model.body.clone().or_else(|| {
                self.model
                    .row
                    .body_raw
                    .as_deref()
                    .and_then(|raw| format_tool_body(self.model.row.variant, raw))
            })
        } else {
            None
        }
    }
}

impl Render for BashToolRow {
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
        let ink = mix(p.alias_label_tertiary, p.alias_label_secondary, hover);
        let error = p.alias_state_error_primary;
        let warning = p.alias_state_warn_label;
        let summary_text = self
            .model
            .settlement_line
            .as_deref()
            .unwrap_or(&self.model.normal_summary);
        let summary_color =
            if self.model.exit_label.is_none() && self.model.state == ToolRowState::Error {
                error
            } else if self.model.exit_label.is_none() && self.model.state == ToolRowState::Stopped {
                warning
            } else {
                ink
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
        let mut row = div()
            .id("bash-tool-summary")
            .flex()
            .items_center()
            .min_w_0()
            .h(px(row_height))
            .overflow_hidden()
            .font_family(ty.text_family.clone())
            .text_size(px(ty.secondary_size()))
            .line_height(px(row_height))
            .text_color(ink)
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
                            .child(icon("api-outline").size(icon_size).color(ink)),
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
                                .child(
                                    icon(if open {
                                        "chevron-up-outline"
                                    } else {
                                        "chevron-down-outline"
                                    })
                                    .size(icon_size)
                                    .color(ink),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(shimmer(ink, 0.2))
                    .child(self.title.clone()),
            )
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
                    .text_color(shimmer(summary_color, 0.72))
                    .child(summary_text.to_owned()),
            );
        if let Some(exit) = &self.model.exit_label {
            row = row.child(
                div()
                    .flex_none()
                    .ml(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(8.))
                    .py(px(1.))
                    .rounded_full()
                    .bg(p.alias_bg_module_platform)
                    .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                    .text_size(px(11.))
                    .line_height(px(17.))
                    .whitespace_nowrap()
                    .text_color(p.alias_label_secondary)
                    .child(div().flex_none().size(px(4.)).rounded_full().bg(error))
                    .child(exit.clone()),
            );
        }
        if let Some(status) = &self.model.status {
            row = row.child(
                div()
                    .absolute()
                    .size(px(1.))
                    .overflow_hidden()
                    .child(status.clone()),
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
            .id("bash-tool-card")
            .group("bash-tool-card")
            .flex()
            .flex_col()
            .child(row);
        if open {
            let border = p.alias_border_l1;
            let divider = p.alias_border_l2;
            let bg = p.alias_markdown_code_block;
            let caption = p.alias_label_caption;
            let text_color = p.alias_label_secondary;
            let body = if let Some((terminal, localized)) = &self.model.terminal {
                let mut terminal_view = div()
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
                    .line_height(px(18.));
                let mut head = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .border_b(px(0.5))
                    .border_color(divider)
                    .text_color(text_color)
                    .child(localized.command.clone());
                if let Some(cwd) = &terminal.cwd {
                    head = head.child(div().flex_none().text_color(caption).child(cwd.clone()));
                }
                terminal_view = terminal_view.child(head);
                let output = terminal.output.clone().unwrap_or_default();
                terminal_view = terminal_view.child(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .max_h(px(224.))
                        .overflow_hidden()
                        .text_color(text_color)
                        .child(if output.is_empty() {
                            self.labels.output.clone()
                        } else {
                            output
                        }),
                );
                terminal_view
            } else {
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
                let input = self.body_input();
                let output = self.model.row.output.clone();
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
                io
            };
            card = card.child(
                div().flex().flex_col().child(
                    div().max_h(px(260.)).overflow_hidden().child(
                        scroll_area("bash-body-scroll", &self.scroll, Elevation::L1, body, cx)
                            .on_scroll_wheel(|_, window, _| window.refresh()),
                    ),
                ),
            );
            if let Some(inspect) = self.inspect.clone() {
                let button = div()
                    .id("inspect-bash-tool")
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
                        .group_hover("bash-tool-card", |s| s.opacity(1.))
                        .focus(|s| s.opacity(1.))
                } else {
                    button
                }));
            }
        }
        card
    }
}
