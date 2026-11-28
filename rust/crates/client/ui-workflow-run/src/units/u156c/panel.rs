//! Native GPUI workflow-run panel: geometry, copy, disclosure behavior, state
//! dots, focus-deferred completion collapse, and child-session navigation.

use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use dsh_ui_prelude::{
    ActiveTheme, Catalog, FocusRing, InputModality, Locale, div,
    gpui::{
        self, Animation, AnimationExt, AnyElement, App, ClickEvent, Context, ElementId,
        FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
        ParentElement, Render, Rgba, StatefulInteractiveElement, Styled, Window, canvas, point, px,
        relative,
    },
    icon,
    metrics::{motion, radius},
};

use super::{
    locales::{self, WorkflowRunKey, member_count, readable_member, readable_phase, status_text},
    model::{
        DisclosureFacts, DisclosureMode, DisclosureState, SessionId, SubagentMode,
        WorkflowRunChatData, WorkflowRunMemberData, WorkflowRunPhaseData, WorkflowRunStatus,
        WorkflowSessionListState, WorkflowSessionStatuses, advance_disclosure_state,
        collapse_pending, initial_disclosure_state, navigable_members, phase_disclosure_facts,
        phase_status_summary, run_disclosure_facts, subagent_address,
    },
};

/// Navigation action injected by the workspace/session owner. The full slot
/// injection lane is outside this unit; this closure is the narrow native seam.
pub type OpenSession = Rc<dyn Fn(super::model::SubagentAddress)>;

#[derive(Clone, Debug)]
struct WorkflowDisclosureState {
    run: DisclosureState,
    phases: HashMap<String, DisclosureState>,
}

/// One status-driven workflow run entity. Keep the entity keyed by the durable
/// Conversation node key so durable remounts intentionally reinitialize manual
/// disclosure choices, as the React renderer does.
pub struct WorkflowRunPanel {
    node_key: String,
    data: WorkflowRunChatData,
    parent_session_id: SessionId,
    open_session: OpenSession,
    sessions: WorkflowSessionListState,
    statuses: WorkflowSessionStatuses,
    disclosures: WorkflowDisclosureState,
    run_header_focus: FocusHandle,
    run_content_focus: FocusHandle,
    phase_header_focus: HashMap<String, FocusHandle>,
    phase_content_focus: HashMap<String, FocusHandle>,
    member_focus: HashMap<u64, FocusHandle>,
    run_hover: HoverTween,
    phase_hover: HashMap<String, HoverTween>,
    reduced_motion: bool,
    hover_available: bool,
    _run_focus_out: gpui::Subscription,
    _phase_focus_out: HashMap<String, gpui::Subscription>,
}

impl WorkflowRunPanel {
    pub fn new(
        node_key: impl Into<String>,
        data: WorkflowRunChatData,
        parent_session_id: SessionId,
        open_session: OpenSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let run_header_focus = cx.focus_handle();
        let run_content_focus = cx.focus_handle();
        let run_focus_out = cx.on_focus_out(&run_content_focus, window, |this, _, _, cx| {
            this.settle_run_pending(cx);
        });
        let phase_facts = facts_by_phase(&data);
        let run_facts = run_disclosure_facts(data.status, &phase_facts);
        let now = Instant::now();
        let mut panel = Self {
            node_key: node_key.into(),
            disclosures: WorkflowDisclosureState {
                run: initial_disclosure_state(run_facts),
                phases: phase_facts
                    .iter()
                    .map(|(key, facts)| (key.clone(), initial_disclosure_state(*facts)))
                    .collect(),
            },
            data,
            parent_session_id,
            open_session,
            sessions: WorkflowSessionListState::default(),
            statuses: HashMap::new(),
            run_header_focus,
            run_content_focus,
            phase_header_focus: HashMap::new(),
            phase_content_focus: HashMap::new(),
            member_focus: HashMap::new(),
            run_hover: HoverTween::new(now),
            phase_hover: HashMap::new(),
            reduced_motion: false,
            hover_available: true,
            _run_focus_out: run_focus_out,
            _phase_focus_out: HashMap::new(),
        };
        panel.ensure_focus_entries(window, cx);
        panel
    }

    /// Replace the keyed Chat payload and advance status-driven disclosures.
    pub fn update_data(
        &mut self,
        data: WorkflowRunChatData,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.data = data;
        self.ensure_focus_entries(window, cx);
        self.advance_disclosures(window, cx);
        cx.notify();
    }

    /// Supply the session-list and observed-running facts used to decide member navigation.
    pub fn update_navigation(
        &mut self,
        sessions: WorkflowSessionListState,
        statuses: WorkflowSessionStatuses,
        cx: &mut Context<Self>,
    ) {
        self.sessions = sessions;
        self.statuses = statuses;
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

    pub fn data(&self) -> &WorkflowRunChatData {
        &self.data
    }

    pub fn disclosures(&self) -> (bool, HashMap<String, bool>) {
        (
            self.disclosures.run.open,
            self.disclosures
                .phases
                .iter()
                .map(|(key, state)| (key.clone(), state.open))
                .collect(),
        )
    }

    fn ensure_focus_entries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys = self
            .data
            .phases
            .iter()
            .map(|phase| phase.key.clone())
            .collect::<Vec<_>>();
        for key in &keys {
            if !self.phase_header_focus.contains_key(key) {
                self.phase_header_focus
                    .insert(key.clone(), cx.focus_handle());
            }
            if !self.phase_content_focus.contains_key(key) {
                let handle = cx.focus_handle();
                let owned = key.clone();
                let subscription = cx.on_focus_out(&handle, window, move |this, _, _, cx| {
                    this.settle_phase_pending(&owned, cx);
                });
                self.phase_content_focus.insert(key.clone(), handle);
                self._phase_focus_out.insert(key.clone(), subscription);
            }
            self.phase_hover
                .entry(key.clone())
                .or_insert_with(|| HoverTween::new(Instant::now()));
        }
        self.phase_header_focus
            .retain(|key, _| keys.iter().any(|current| current == key));
        self.phase_content_focus
            .retain(|key, _| keys.iter().any(|current| current == key));
        self.phase_hover
            .retain(|key, _| keys.iter().any(|current| current == key));
        self._phase_focus_out
            .retain(|key, _| keys.iter().any(|current| current == key));

        let member_seqs = self
            .data
            .phases
            .iter()
            .flat_map(|phase| phase.members.iter().map(|member| member.seq))
            .collect::<Vec<_>>();
        for seq in &member_seqs {
            if !self.member_focus.contains_key(seq) {
                self.member_focus.insert(*seq, cx.focus_handle());
            }
        }
        self.member_focus
            .retain(|seq, _| member_seqs.iter().any(|current| current == seq));
    }

    fn advance_disclosures(&mut self, window: &Window, cx: &mut Context<Self>) {
        let phase_facts = facts_by_phase(&self.data);
        let run_facts = run_disclosure_facts(self.data.status, &phase_facts);
        let mut phases = HashMap::new();
        let mut phase_started_cycle = false;
        for (key, facts) in &phase_facts {
            let focus_within = self
                .phase_content_focus
                .get(key)
                .is_some_and(|handle| handle.contains_focused(window, cx));
            let previous = self.disclosures.phases.get(key).copied();
            let next = previous.map_or_else(
                || initial_disclosure_state(*facts),
                |previous| advance_disclosure_state(previous, *facts, focus_within),
            );
            if let Some(previous) = previous {
                if previous.facts.mode == DisclosureMode::Clean
                    && (facts.mode != DisclosureMode::Clean
                        || facts.activity_count != previous.facts.activity_count)
                {
                    phase_started_cycle = true;
                }
            }
            phases.insert(key.clone(), next);
        }
        let run_focus_within = self.run_content_focus.contains_focused(window, cx);
        let advanced_run =
            advance_disclosure_state(self.disclosures.run, run_facts, run_focus_within);
        let run =
            if phase_started_cycle && run_facts.mode != DisclosureMode::Clean && !advanced_run.open
            {
                DisclosureState {
                    open: true,
                    pending_clean_collapse: false,
                    ..advanced_run
                }
            } else {
                advanced_run
            };
        self.disclosures = WorkflowDisclosureState { run, phases };
    }

    fn toggle_run(&mut self, cx: &mut Context<Self>) {
        self.disclosures.run.open = !self.disclosures.run.open;
        self.disclosures.run.pending_clean_collapse = false;
        if !self.disclosures.run.open {
            // Outer hiding unmounts all phase content in the React oracle. Since
            // that content can no longer retain focus, pending completion settles now.
            for state in self.disclosures.phases.values_mut() {
                *state = collapse_pending(*state);
            }
        }
        cx.notify();
    }

    fn toggle_phase(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(state) = self.disclosures.phases.get_mut(key) else {
            return;
        };
        state.open = !state.open;
        state.pending_clean_collapse = false;
        cx.notify();
    }

    fn settle_run_pending(&mut self, cx: &mut Context<Self>) {
        let next = collapse_pending(self.disclosures.run);
        if next != self.disclosures.run {
            self.disclosures.run = next;
            cx.notify();
        }
    }

    fn settle_phase_pending(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(state) = self.disclosures.phases.get_mut(key) else {
            return;
        };
        let next = collapse_pending(*state);
        if next != *state {
            *state = next;
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_header(
        &mut self,
        locale: Locale,
        ink: Rgba,
        tertiary: Rgba,
        delta: f32,
        secondary: f32,
        secondary_delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let open = self.disclosures.run.open;
        let pending = self.disclosures.run.pending_clean_collapse;
        let count = self
            .data
            .phases
            .iter()
            .map(|phase| phase.members.len())
            .sum();
        let title = locales::format(
            locale,
            WorkflowRunKey::RunTitle,
            &[("name", &self.data.name)],
        );
        let status = self.data.status;
        let chevron = if open {
            "chevron-up-outline"
        } else {
            "chevron-right-outline"
        };
        let glyph_size = 14.0 + delta;
        let key = self.node_key.clone();
        let row_hover = self
            .run_hover
            .value(Instant::now(), self.reduced_motion || !self.hover_available);
        let mut row = disclosure_row_base(
            ElementId::Name(format!("workflow-run-header:{key}").into()),
            ink,
            true,
            delta,
        )
        .px(px(8.0))
        .rounded(px(radius::MD))
        .bg(cx.theme().palette.alias_bg_module_platform)
        .track_focus(&self.run_header_focus)
        .tab_index(0)
        .focus_ring_inset(cx)
        .cursor_pointer()
        .on_hover(cx.listener(|this, over: &bool, _, cx| {
            this.run_hover
                .set(*over, this.reduced_motion || !this.hover_available);
            cx.notify();
        }))
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            if pending {
                window.prevent_default();
            }
        })
        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
            if !event.is_keyboard() {
                this.toggle_run(cx);
            }
        }))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if disclosure_key(event) {
                window.prevent_default();
                cx.stop_propagation();
                this.toggle_run(cx);
            }
        }));
        row = row
            .child(leading_box(delta).child(icon(chevron).size(glyph_size).color(ink)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.42))
                            .truncate()
                            .font_weight(FontWeight(510.0))
                            .text_size(px(secondary))
                            .line_height(px(24.0 + delta))
                            .child(title),
                    )
                    .child(separator(tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(secondary))
                            .line_height(px(18.0 + secondary_delta))
                            .child(member_count(locale, count)),
                    )
                    .child(status_tail(
                        status,
                        locale,
                        &format!("{key}:run"),
                        self.reduced_motion,
                        cx,
                    )),
            );
        if self.hover_available && !self.reduced_motion && self.run_hover.animating(Instant::now())
        {
            window.request_animation_frame();
        }
        let _ = row_hover;
        row
    }

    #[allow(clippy::too_many_arguments)]
    fn phase_header(
        &mut self,
        phase: &WorkflowRunPhaseData,
        open: bool,
        pending: bool,
        locale: Locale,
        ink: Rgba,
        tertiary: Rgba,
        delta: f32,
        secondary: f32,
        secondary_delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let title = readable_phase(locale, phase.phase.as_deref());
        let summary = phase_status_summary(locale, &phase.members);
        let count = member_count(locale, phase.members.len());
        let key = phase.key.clone();
        let focus = self
            .phase_header_focus
            .get(&phase.key)
            .cloned()
            .unwrap_or_else(|| cx.focus_handle());
        let chevron = if open {
            "chevron-up-outline"
        } else {
            "chevron-right-outline"
        };
        let glyph_size = 14.0 + delta;
        let hover_key = key.clone();
        let toggle_key = key.clone();
        let element_id =
            ElementId::Name(format!("workflow-phase-header:{}:{key}", self.node_key).into());
        let row = disclosure_row_base(element_id, ink, false, delta)
            .track_focus(&focus)
            .tab_index(0)
            .focus_ring_inset(cx)
            .cursor_pointer()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let reduced = this.reduced_motion || !this.hover_available;
                this.phase_hover
                    .entry(hover_key.clone())
                    .or_insert_with(|| HoverTween::new(Instant::now()))
                    .set(*over, reduced);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                if pending {
                    window.prevent_default();
                }
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    this.toggle_phase(&toggle_key, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if disclosure_key(event) {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.toggle_phase(&key, cx);
                }
            }));
        if self
            .phase_hover
            .get(&phase.key)
            .is_some_and(|hover| hover.animating(Instant::now()))
            && self.hover_available
            && !self.reduced_motion
        {
            window.request_animation_frame();
        }
        row.child(leading_box(delta).child(icon(chevron).size(glyph_size).color(ink)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_initial()
                            .min_w_0()
                            .max_w(relative(0.42))
                            .truncate()
                            .text_size(px(secondary))
                            .line_height(px(24.0 + delta))
                            .child(title),
                    )
                    .child(separator(tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(secondary))
                            .line_height(px(20.0 + secondary_delta))
                            .child(count),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(132.0 + secondary_delta * 10.0))
                            .truncate()
                            .text_right()
                            .text_size(px(secondary))
                            .line_height(px(20.0 + secondary_delta))
                            .child(summary),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn member_row(
        &mut self,
        member: &WorkflowRunMemberData,
        mode: Option<SubagentMode>,
        locale: Locale,
        delta: f32,
        secondary: f32,
        secondary_delta: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let name = readable_member(locale, &member.label);
        let focus = self
            .member_focus
            .get(&member.seq)
            .cloned()
            .unwrap_or_else(|| cx.focus_handle());
        let focused = focus.is_focused(window);
        let navigable = mode.is_some();
        let render_button = navigable || focused;
        let group = format!("workflow-member-label:{}:{}", self.node_key, member.seq);
        let mut row = div()
            .id(ElementId::NamedInteger(
                format!("workflow-member:{}", self.node_key).into(),
                member.seq,
            ))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(12.0))
            .w_full()
            .min_w_0()
            .min_h(px(24.0 + delta))
            .rounded(px(radius::SM))
            .text_color(palette.alias_label_secondary)
            .child(
                div()
                    .flex_none()
                    .w(px(16.0))
                    .h(px(24.0 + delta))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(state_dot(
                        dot_state(member.status),
                        &format!("{}:member:{}", self.node_key, member.seq),
                        self.reduced_motion,
                        cx,
                    )),
            );
        if render_button {
            row = row.track_focus(&focus);
        }
        if navigable {
            row = row.tab_index(0).cursor_pointer();
        }
        let mut label_wrap = div()
            .flex()
            .flex_1()
            .min_w_0()
            .h(px(24.0 + delta))
            .items_center()
            .px(px(2.0))
            .rounded(px(radius::SM));
        if focused && InputModality::current(cx) == InputModality::Keyboard {
            label_wrap = label_wrap.shadow(vec![cx.theme().focus_ring()]);
        }
        let mut label = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(14.0 + delta))
            .line_height(px(24.0 + delta))
            .text_color(if navigable {
                palette.alias_link
            } else {
                palette.alias_label_secondary
            })
            .child(name.clone());
        if navigable {
            label = label
                .font_weight(FontWeight::MEDIUM)
                .group_hover(group, |style| style.underline());
            if focused {
                label = label.underline();
            }
        }
        row = row.child(label_wrap.child(label)).child(
            div()
                .flex_none()
                .w(px(64.0))
                .truncate()
                .text_right()
                .text_size(px(secondary))
                .line_height(px(20.0 + secondary_delta))
                .text_color(palette.alias_label_secondary)
                .child(status_text(locale, member.status)),
        );
        if let Some(mode) = mode {
            let click_open_session = self.open_session.clone();
            let click_parent = self.parent_session_id.clone();
            let click_child = member.child_id.clone();
            let key_open_session = self.open_session.clone();
            let key_parent = self.parent_session_id.clone();
            let key_child = member.child_id.clone();
            row = row
                .on_click(move |event: &ClickEvent, _, _| {
                    if !event.is_keyboard() {
                        click_open_session(subagent_address(&click_parent, &click_child, mode));
                    }
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if disclosure_key(event) {
                        window.prevent_default();
                        cx.stop_propagation();
                        key_open_session(subagent_address(&key_parent, &key_child, mode));
                    }
                });
        }
        row.into_any_element()
    }
}

impl Render for WorkflowRunPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let palette = theme.palette;
        let typography = &theme.typography;
        let delta = typography.delta();
        let secondary = typography.secondary_size();
        let secondary_delta = secondary - 13.0;
        let locale = cx.global::<Catalog>().locale();
        let run_hover = self
            .run_hover
            .value(Instant::now(), self.reduced_motion || !self.hover_available);
        let ink = mix(
            palette.alias_label_tertiary,
            palette.alias_label_secondary,
            run_hover,
        );
        let mut disclosure = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .font_family(typography.text_family.clone())
            .child(self.run_header(
                locale,
                ink,
                palette.alias_label_tertiary,
                delta,
                secondary,
                secondary_delta,
                window,
                cx,
            ));
        if self.disclosures.run.open {
            let mut phase_list = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .min_w_0()
                .pt(px(4.0))
                .pl(px(30.0 + delta))
                .track_focus(&self.run_content_focus);
            if self.data.phases.is_empty() {
                phase_list = phase_list.child(
                    div()
                        .text_color(palette.alias_label_tertiary)
                        .text_size(px(secondary))
                        .line_height(px(20.0 + secondary_delta))
                        .child(locales::message(locale, WorkflowRunKey::RunEmpty)),
                );
            } else {
                let navigable = navigable_members(
                    &self.sessions,
                    &self.data.phases,
                    &self.parent_session_id,
                    &self.statuses,
                );
                let phases = self.data.phases.clone();
                for phase in phases {
                    let facts = phase_disclosure_facts(&phase);
                    let disclosure_state = self
                        .disclosures
                        .phases
                        .get(&phase.key)
                        .copied()
                        .unwrap_or_else(|| initial_disclosure_state(facts));
                    let phase_hover = self
                        .phase_hover
                        .get_mut(&phase.key)
                        .map(|hover| {
                            hover
                                .value(Instant::now(), self.reduced_motion || !self.hover_available)
                        })
                        .unwrap_or(0.0);
                    let phase_ink = mix(
                        palette.alias_label_tertiary,
                        palette.alias_label_secondary,
                        phase_hover,
                    );
                    let mut section = div().min_w_0().child(self.phase_header(
                        &phase,
                        disclosure_state.open,
                        disclosure_state.pending_clean_collapse,
                        locale,
                        phase_ink,
                        palette.alias_label_tertiary,
                        delta,
                        secondary,
                        secondary_delta,
                        window,
                        cx,
                    ));
                    if disclosure_state.open {
                        let content_focus = self
                            .phase_content_focus
                            .get(&phase.key)
                            .cloned()
                            .unwrap_or_else(|| cx.focus_handle());
                        let mut members = div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .pl(px(22.0 + delta))
                            .track_focus(&content_focus);
                        for member in &phase.members {
                            members = members.child(self.member_row(
                                member,
                                navigable.get(&member.child_id).copied(),
                                locale,
                                delta,
                                secondary,
                                secondary_delta,
                                window,
                                cx,
                            ));
                        }
                        section = section.child(members);
                    }
                    phase_list = phase_list.child(section);
                }
            }
            disclosure = disclosure.child(phase_list);
        }
        disclosure
    }
}

fn facts_by_phase(data: &WorkflowRunChatData) -> Vec<(String, DisclosureFacts)> {
    data.phases
        .iter()
        .map(|phase| (phase.key.clone(), phase_disclosure_facts(phase)))
        .collect()
}

fn disclosure_key(event: &KeyDownEvent) -> bool {
    matches!(event.keystroke.key.as_str(), "enter" | "space")
}

fn disclosure_row_base(
    id: ElementId,
    ink: Rgba,
    run: bool,
    _delta: f32,
) -> gpui::Stateful<gpui::Div> {
    let row = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .w_full()
        .min_w_0()
        .h(px(32.0))
        .overflow_hidden()
        .text_color(ink);
    if run { row } else { row }
}

fn leading_box(delta: f32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(16.0 + delta))
        .flex()
        .items_center()
        .justify_center()
}

fn separator(color: Rgba) -> gpui::Div {
    div().flex_none().size(px(2.0)).rounded_full().bg(color)
}

fn status_tail(
    status: WorkflowRunStatus,
    locale: Locale,
    id: &str,
    reduced_motion: bool,
    cx: &App,
) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .h(px(20.0))
        .items_center()
        .gap(px(4.0))
        .overflow_hidden()
        .text_size(px(11.0))
        .font_weight(FontWeight(510.0))
        .line_height(px(16.0))
        .whitespace_nowrap()
        .child(state_dot(dot_state(status), id, reduced_motion, cx))
        .child(status_text(locale, status))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DotState {
    Done,
    Warning,
    Ongoing,
    Error,
}

const fn dot_state(status: WorkflowRunStatus) -> DotState {
    match status {
        WorkflowRunStatus::Running => DotState::Ongoing,
        WorkflowRunStatus::Completed => DotState::Done,
        WorkflowRunStatus::Failed => DotState::Error,
        WorkflowRunStatus::Cancelled | WorkflowRunStatus::Interrupted => DotState::Warning,
    }
}

fn state_dot(state: DotState, id: &str, reduced_motion: bool, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    match state {
        DotState::Ongoing => spinner(
            id,
            14.0,
            palette.alias_label_tertiary.into(),
            reduced_motion,
        ),
        DotState::Done => solid_dot(palette.alias_state_success_primary),
        DotState::Warning => solid_dot(palette.alias_state_warn_primary),
        DotState::Error => solid_dot(palette.alias_state_error_primary),
    }
}

fn solid_dot(color: Rgba) -> AnyElement {
    div()
        .flex_none()
        .size(px(10.0))
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .into_any_element()
}

fn spinner_epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn spinner(id: &str, edge: f32, color: Hsla, reduced_motion: bool) -> AnyElement {
    if reduced_motion {
        return spinner_canvas(0.0, true, edge, color).into_any_element();
    }
    let progress = Rc::new(Cell::new(0.0_f32));
    let paint_progress = progress.clone();
    let canvas = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            paint_spinner(bounds, paint_progress.get(), false, color, window);
        },
    )
    .size(px(edge))
    .flex_none();
    canvas
        .with_animation(
            ElementId::Name(format!("workflow-state-spinner:{id}").into()),
            Animation::new(Duration::from_millis(1500)).repeat(),
            move |element, _delta| {
                // The oracle pins every CSS spinner to document time zero. Deriving
                // phase from one process epoch keeps separately mounted GPUI canvases
                // in the same step instead of restarting each loader at mount time.
                let elapsed = spinner_epoch().elapsed().as_secs_f32() % 1.5;
                progress.set(elapsed / 1.5);
                element
            },
        )
        .into_any_element()
}

fn spinner_canvas(progress: f32, reduced: bool, edge: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            paint_spinner(bounds, progress, reduced, color, window);
        },
    )
    .size(px(edge))
    .flex_none()
}

fn paint_spinner(
    bounds: gpui::Bounds<gpui::Pixels>,
    progress: f32,
    reduced: bool,
    color: Hsla,
    window: &mut Window,
) {
    let width = bounds.size.width / px(1.0);
    let scale = width / 24.0;
    let radius = 9.5 * scale;
    let stroke = 2.0 * scale;
    let center_x = bounds.origin.x + px(width / 2.0);
    let center_y = bounds.origin.y + px((bounds.size.height / px(1.0)) / 2.0);
    let point_at = |degrees: f32| {
        let radians = degrees.to_radians();
        point(
            center_x + px(radius * radians.cos()),
            center_y + px(radius * radians.sin()),
        )
    };
    let track_color = Hsla {
        a: color.a * 0.25,
        ..color
    };
    paint_circle_track(point_at, radius, stroke, track_color, window);

    let circumference = 2.0 * std::f32::consts::PI * 9.5;
    // CSS keyframes interpolate each half-cycle separately: 12→24 over
    // 0–50%, then 24→12 over 50–100%, with ease-in-out inside each segment.
    // The paired dash offsets (-6 then back to 0) keep the arc centered.
    let dash_units = if reduced {
        18.0
    } else {
        let eased = if progress < 0.5 {
            motion::cubic_bezier((0.42, 0.0, 0.58, 1.0), progress * 2.0)
        } else {
            1.0 - motion::cubic_bezier((0.42, 0.0, 0.58, 1.0), (progress - 0.5) * 2.0)
        };
        12.0 + 12.0 * eased
    };
    let arc_degrees = dash_units / circumference * 360.0;
    let center_units = 6.0;
    let center_degrees = if reduced {
        center_units / circumference * 360.0
    } else {
        progress * 360.0 + center_units / circumference * 360.0
    };
    paint_round_arc(
        point_at,
        radius,
        stroke,
        center_degrees - arc_degrees / 2.0,
        arc_degrees,
        color,
        window,
    );
}

fn paint_circle_track(
    point_at: impl Fn(f32) -> gpui::Point<gpui::Pixels>,
    radius: f32,
    stroke: f32,
    color: Hsla,
    window: &mut Window,
) {
    let mut path = gpui::PathBuilder::stroke(px(stroke));
    path.move_to(point_at(0.0));
    path.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        true,
        true,
        point_at(180.0),
    );
    path.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        true,
        true,
        point_at(360.0),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn paint_round_arc(
    point_at: impl Fn(f32) -> gpui::Point<gpui::Pixels>,
    radius: f32,
    stroke: f32,
    start_degrees: f32,
    arc_degrees: f32,
    color: Hsla,
    window: &mut Window,
) {
    if arc_degrees <= 0.0 {
        return;
    }
    let end_degrees = start_degrees + arc_degrees.min(359.999);
    let mut path = gpui::PathBuilder::stroke(px(stroke));
    path.move_to(point_at(start_degrees));
    path.arc_to(
        point(px(radius), px(radius)),
        px(0.0),
        arc_degrees > 180.0,
        true,
        point_at(end_degrees),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
    // GPUI's public stroke builder does not expose line caps; the endpoint
    // discs reproduce the oracle's `stroke-linecap: round` exactly at this size.
    for degrees in [start_degrees, end_degrees] {
        let center = point_at(degrees);
        let cap_radius = stroke / 2.0;
        let mut cap = gpui::PathBuilder::fill();
        cap.move_to(point(center.x + px(cap_radius), center.y));
        cap.arc_to(
            point(px(cap_radius), px(cap_radius)),
            px(0.0),
            true,
            true,
            point(center.x - px(cap_radius), center.y),
        );
        cap.arc_to(
            point(px(cap_radius), px(cap_radius)),
            px(0.0),
            true,
            true,
            point(center.x + px(cap_radius), center.y),
        );
        if let Ok(cap) = cap.build() {
            window.paint_path(cap, color);
        }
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

#[derive(Clone, Copy, Debug)]
struct HoverTween {
    start: Instant,
    from: f32,
    over: bool,
}

impl HoverTween {
    fn new(now: Instant) -> Self {
        Self {
            start: now,
            from: 0.0,
            over: false,
        }
    }

    fn value(&self, now: Instant, reduced: bool) -> f32 {
        let to = f32::from(u8::from(self.over));
        if reduced {
            return to;
        }
        let t =
            now.saturating_duration_since(self.start).as_secs_f32() / motion::FAST.as_secs_f32();
        self.from + (to - self.from) * motion::cubic_bezier((0.25, 0.1, 0.25, 1.0), t)
    }

    fn animating(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < motion::FAST
            && self.value(now, false) != f32::from(u8::from(self.over))
    }

    fn set(&mut self, over: bool, reduced: bool) {
        if self.over == over {
            return;
        }
        let now = Instant::now();
        self.from = self.value(now, reduced);
        self.start = now;
        self.over = over;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_mapping_matches_state_dot_semantics() {
        assert_eq!(dot_state(WorkflowRunStatus::Running), DotState::Ongoing);
        assert_eq!(dot_state(WorkflowRunStatus::Completed), DotState::Done);
        assert_eq!(dot_state(WorkflowRunStatus::Failed), DotState::Error);
        assert_eq!(dot_state(WorkflowRunStatus::Cancelled), DotState::Warning);
        assert_eq!(dot_state(WorkflowRunStatus::Interrupted), DotState::Warning);
    }

    #[test]
    fn hover_tween_reaches_endpoints() {
        let now = Instant::now();
        let mut hover = HoverTween::new(now);
        assert_eq!(hover.value(now, false), 0.0);
        hover.set(true, true);
        assert_eq!(hover.value(now, true), 1.0);
    }
}
