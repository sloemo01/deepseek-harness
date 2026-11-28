//! Worktree creation/restoration card behavior and native presentation.
//!
//! The assigned `WorktreeProgress.module.css` geometry is materialized here; behavior is
//! kept platform-neutral so the composer integration can supply process effects.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Context, Window};
use dsh_ui_prelude::{ActiveTheme, div, icon, px};

use super::copy::{copy, copy_values};
use super::panel::{Action, small_ghost_button, small_primary_button, waiting_ring};
use super::styles::worktree_progress as geometry;
use crate::units::u044::branch_name::branch_label;
use crate::units::u044::types::{
    ForgeMissingWorktree, ForgePanelWorktree, ForgeSessionWorktree, ForgeWorktreeRestoration,
    ForgeWorktreeWaiting,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Done,
    Running,
    Waiting,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    Fetch,
    Prepare,
    Checkout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub phase: Phase,
    pub label: String,
}

pub fn step_state(steps: &[Step], current: Phase, failed: bool, phase: Phase) -> StepState {
    let at = steps.iter().position(|step| step.phase == current);
    let index = steps.iter().position(|step| step.phase == phase);
    match (index, at) {
        (Some(index), Some(at)) if index == at => {
            if failed {
                StepState::Failed
            } else {
                StepState::Running
            }
        }
        (Some(index), Some(at)) if index < at => StepState::Done,
        _ => StepState::Waiting,
    }
}

/// One creation as the card shows it: the running attempt, or the failed/stopped one a message waits after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreationView {
    pub state: CreationState,
    pub phase: Phase,
    pub branch: Option<String>,
    pub from: Option<String>,
    pub fetch: bool,
    pub message: Option<String>,
    pub exists: bool,
    pub held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreationState {
    Running,
    Failed,
    Stopped,
}

fn phase_of_creation(phase: crate::units::u044::types::WorktreeCreationPhase) -> Phase {
    match phase {
        crate::units::u044::types::WorktreeCreationPhase::Fetch => Phase::Fetch,
        crate::units::u044::types::WorktreeCreationPhase::Prepare => Phase::Prepare,
        crate::units::u044::types::WorktreeCreationPhase::Checkout => Phase::Checkout,
    }
}

/// The running attempt, else the failed or stopped one a message waits after.
pub fn creation_of(worktree: &ForgePanelWorktree) -> Option<CreationView> {
    if let Some(creation) = &worktree.creation {
        return Some(CreationView {
            state: CreationState::Running,
            phase: phase_of_creation(creation.phase),
            branch: Some(creation.branch.clone()),
            from: creation.from.clone(),
            fetch: creation.fetch,
            message: None,
            exists: false,
            held: creation.held,
        });
    }
    if worktree.waiting != Some(ForgeWorktreeWaiting::Creation) {
        return None;
    }
    if let Some(failure) = &worktree.failure {
        return Some(CreationView {
            state: CreationState::Failed,
            phase: phase_of_creation(failure.phase),
            branch: failure.branch.clone(),
            from: failure.from.clone(),
            fetch: failure.fetch,
            message: Some(failure.message.clone()),
            exists: failure.exists,
            held: false,
        });
    }
    Some(CreationView {
        state: CreationState::Stopped,
        phase: Phase::Prepare,
        branch: None,
        from: worktree
            .request
            .as_ref()
            .and_then(|request| request.from.clone()),
        fetch: false,
        message: None,
        exists: false,
        held: false,
    })
}

/// Steps of a creation, fetching a remote base first when requested.
pub fn creation_steps(creation: &CreationView, locale: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    if creation.fetch {
        if let Some(from) = creation.from.as_deref() {
            steps.push(Step {
                phase: Phase::Fetch,
                label: copy_values(locale, "creation.fetch", &[("branch", branch_label(from))]),
            });
        }
    }
    steps.push(Step {
        phase: Phase::Prepare,
        label: copy(locale, "creation.prepare"),
    });
    steps.push(Step {
        phase: Phase::Checkout,
        label: copy(locale, "creation.checkout"),
    });
    steps
}

pub fn restoration_steps(locale: &str) -> Vec<Step> {
    vec![
        Step {
            phase: Phase::Prepare,
            label: copy(locale, "restoration.prepare"),
        },
        Step {
            phase: Phase::Checkout,
            label: copy(locale, "creation.checkout"),
        },
    ]
}

pub fn creation_title(state: CreationState, locale: &str) -> String {
    copy(
        locale,
        match state {
            CreationState::Running => "creation.title",
            CreationState::Failed => "creation.failed",
            CreationState::Stopped => "creation.stopped",
        },
    )
}

/// Ordered footer actions of a failed or stopped attempt. The first is primary.
pub fn waiting_actions(creation: &CreationView, named: bool, locale: &str) -> Vec<WaitingAction> {
    let again = WaitingAction {
        key: "retry",
        label: copy(locale, "creation.retry"),
        fetch: Some(true),
        rename: false,
    };
    if creation.state == CreationState::Failed && creation.phase == Phase::Fetch {
        vec![
            again,
            WaitingAction {
                key: "fetched",
                label: copy(locale, "creation.useFetched"),
                fetch: Some(false),
                rename: false,
            },
        ]
    } else if creation.state == CreationState::Failed && creation.exists && named {
        vec![
            WaitingAction {
                key: "rename",
                label: copy(locale, "creation.rename"),
                fetch: None,
                rename: true,
            },
            again,
        ]
    } else {
        vec![again]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingAction {
    pub key: &'static str,
    pub label: String,
    pub fetch: Option<bool>,
    pub rename: bool,
}

fn step_icon(state: StepState, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    match state {
        StepState::Done => icon("check-outline")
            .size(14.0)
            .color(p.alias_state_success_primary)
            .into_any_element(),
        StepState::Running => icon("refresh-outline")
            .size(14.0)
            .color(p.alias_label_primary_bluish)
            .into_any_element(),
        StepState::Failed => icon("close-outline")
            .size(14.0)
            .color(p.alias_state_error_primary)
            .into_any_element(),
        StepState::Waiting => waiting_ring(cx).into_any_element(),
    }
}

pub fn steps_element(steps: &[Step], phase: Phase, failed: bool, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(geometry::STEPS_GAP))
        .pl(px(geometry::STEPS_LEFT_PADDING))
        .children(steps.iter().map(|step| {
            let state = step_state(steps, phase, failed, step.phase);
            div()
                .flex()
                .items_center()
                .gap(px(geometry::STEP_GAP))
                .min_h(px(geometry::STEP_MIN_HEIGHT))
                .text_size(px(geometry::FONT_SIZE))
                .line_height(px(geometry::LINE_HEIGHT))
                .text_color(match state {
                    StepState::Running => p.alias_label_primary,
                    StepState::Failed => p.alias_state_error_primary,
                    _ => p.alias_label_secondary,
                })
                .child(step_icon(state, cx))
                .child(step.label.clone())
                .into_any_element()
        }))
}

fn details_element(creation: &CreationView, locale: &str, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let mut rows: Vec<AnyElement> = Vec::new();
    if let Some(branch) = &creation.branch {
        rows.push(detail_row(
            copy(locale, "creation.branch"),
            branch.clone(),
            true,
            cx,
        ));
    }
    rows.push(detail_row(
        copy(locale, "creation.base"),
        creation.from.as_deref().map_or_else(
            || copy(locale, "creation.head"),
            |from| branch_label(from).to_string(),
        ),
        true,
        cx,
    ));
    if let Some(message) = &creation.message {
        rows.push(detail_row(
            copy(locale, "creation.error"),
            message.clone(),
            false,
            cx,
        ));
    }
    let _ = p;
    div()
        .flex()
        .flex_col()
        .gap(px(geometry::DETAILS_ROW_GAP))
        .ml(px(geometry::DETAILS_LEFT_MARGIN))
        .mt(px(2.0))
        .text_size(px(geometry::SMALL_FONT_SIZE))
        .line_height(px(geometry::SMALL_LINE_HEIGHT))
        .children(rows)
}

fn detail_row(label: String, value: String, code: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .gap(px(geometry::DETAILS_COLUMN_GAP))
        .child(
            div()
                .flex_none()
                .text_color(p.alias_label_tertiary)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_color(p.alias_label_secondary)
                .when(code, |element| {
                    element.font_family("JetBrains Mono, Menlo, monospace")
                })
                .child(value),
        )
        .into_any_element()
}

pub type RetryWorktree = Rc<dyn Fn(bool)>;
pub type RenameWorktree = Action;

/// Native creation card. Rename dialog submission stays behind the supplied `rename`
/// boundary because that dialog belongs to a separate migration unit.
pub struct CreationCardView {
    pub creation: CreationView,
    pub open_request_name: Option<String>,
    pub locale: String,
    pub stop: Action,
    pub retry: RetryWorktree,
    pub withdraw: Action,
    pub rename: RenameWorktree,
    details_open: bool,
}

impl CreationCardView {
    pub fn new(
        creation: CreationView,
        open_request_name: Option<String>,
        locale: impl Into<String>,
        stop: Action,
        retry: RetryWorktree,
        withdraw: Action,
        rename: RenameWorktree,
    ) -> Self {
        Self {
            creation,
            open_request_name,
            locale: locale.into(),
            stop,
            retry,
            withdraw,
            rename,
            details_open: false,
        }
    }

    pub fn details_open(&self) -> bool {
        self.details_open
    }
}

impl Render for CreationCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let running = self.creation.state == CreationState::Running;
        let failed = self.creation.state == CreationState::Failed;
        let title = creation_title(self.creation.state, self.locale.as_str());
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(geometry::CARD_GAP))
            .w_full()
            .pt(px(geometry::CARD_PADDING_TOP))
            .pr(px(geometry::CARD_PADDING_RIGHT))
            .pb(px(geometry::CARD_PADDING_BOTTOM))
            .pl(px(geometry::CARD_PADDING_LEFT))
            .rounded(px(7.0))
            .bg(p.menu_surface_fill)
            .shadow(cx.theme().elevation_soft(p.alias_border_l1))
            .text_size(px(geometry::FONT_SIZE))
            .line_height(px(geometry::LINE_HEIGHT))
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(geometry::HEADER_GAP))
                    .pr(px(geometry::HEADER_PADDING_RIGHT))
                    .child(
                        icon(if failed {
                            "warning-triangle-outline"
                        } else {
                            "branch-outline"
                        })
                        .size(14.0)
                        .color(if failed {
                            p.alias_state_warn_primary
                        } else {
                            p.alias_label_tertiary
                        }),
                    )
                    .child(div().font_weight(gpui::FontWeight::MEDIUM).child(title))
                    .children(self.creation.branch.as_ref().map(|branch| {
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .font_family("JetBrains Mono, Menlo, monospace")
                            .text_size(px(12.0))
                            .text_color(p.alias_label_tertiary)
                            .child(branch.clone())
                    })),
            );
        if self.creation.state != CreationState::Stopped {
            card = card.child(steps_element(
                &creation_steps(&self.creation, &self.locale),
                self.creation.phase,
                failed,
                cx,
            ));
        }
        if self.details_open || failed {
            card = card.child(details_element(&self.creation, &self.locale, cx));
        }
        if !running {
            card = card.child(
                div()
                    .ml(px(22.0))
                    .text_size(px(geometry::SMALL_FONT_SIZE))
                    .line_height(px(geometry::SMALL_LINE_HEIGHT))
                    .text_color(p.alias_label_secondary)
                    .child(copy(&self.locale, "creation.waiting")),
            );
        }

        let mut footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .min_h(px(geometry::FOOTER_MIN_HEIGHT));
        if running {
            let open = self.details_open;
            footer = footer.child(
                div()
                    .id("creation-details-disclosure")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(geometry::DISCLOSURE_HEIGHT))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .hover(|style| {
                        style
                            .bg(p.alias_interactive_bg_hover)
                            .text_color(p.alias_label_secondary)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.details_open = !this.details_open;
                        cx.notify();
                    }))
                    .child(
                        icon(if open {
                            "chevron-down-outline"
                        } else {
                            "chevron-right-outline"
                        })
                        .size(12.0),
                    )
                    .child(copy(&self.locale, "creation.details")),
            );
        } else {
            let mut actions = div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(4.0))
                .ml_auto();
            for (index, action) in waiting_actions(
                &self.creation,
                self.open_request_name.is_some(),
                &self.locale,
            )
            .into_iter()
            .enumerate()
            {
                let effect: Action = if action.rename {
                    self.rename.clone()
                } else {
                    let retry = self.retry.clone();
                    let fetch = action.fetch.unwrap_or(true);
                    Rc::new(move || retry(fetch))
                };
                actions = actions.child(if index == 0 {
                    small_primary_button(("creation-action", index), action.label, Some(effect), cx)
                        .into_any_element()
                } else {
                    small_ghost_button(("creation-action", index), action.label, Some(effect), cx)
                        .into_any_element()
                });
            }
            actions = actions.child(small_ghost_button(
                "creation-skip",
                copy(&self.locale, "creation.skip"),
                Some(self.withdraw.clone()),
                cx,
            ));
            footer = footer.child(actions);
        }
        if self.creation.held {
            footer = footer.child(small_ghost_button(
                "creation-cancel",
                copy(&self.locale, "creation.cancel"),
                Some(self.stop.clone()),
                cx,
            ));
        }
        card.child(footer)
    }
}

/// Native missing-worktree card. `restore` starts the host operation; the host reports
/// failure through `restore_failed`, matching the Promise settlement split in TypeScript.
pub struct MissingCardView {
    pub created: ForgeSessionWorktree,
    pub missing: ForgeMissingWorktree,
    pub restoration: Option<ForgeWorktreeRestoration>,
    pub waiting: bool,
    pub locale: String,
    pub restore: Action,
    pub leave: Action,
    restoring_requested: bool,
    error: Option<String>,
}

impl MissingCardView {
    pub fn new(
        created: ForgeSessionWorktree,
        missing: ForgeMissingWorktree,
        restoration: Option<ForgeWorktreeRestoration>,
        waiting: bool,
        locale: impl Into<String>,
        restore: Action,
        leave: Action,
    ) -> Self {
        Self {
            created,
            missing,
            restoration,
            waiting,
            locale: locale.into(),
            restore,
            leave,
            restoring_requested: false,
            error: None,
        }
    }

    pub fn restore_failed(&mut self, message: Option<String>) {
        self.restoring_requested = false;
        self.error = message;
    }
}

impl Render for MissingCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let restoring = self.restoration.is_some() || self.restoring_requested;
        if restoring {
            let phase = match self.restoration.as_ref().map(|r| r.phase) {
                Some(crate::units::u044::types::WorktreeRestorationPhase::Checkout) => {
                    Phase::Checkout
                }
                _ => Phase::Prepare,
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(geometry::CARD_GAP))
                .pt(px(geometry::CARD_PADDING_TOP))
                .pr(px(geometry::CARD_PADDING_RIGHT))
                .pb(px(geometry::CARD_PADDING_BOTTOM))
                .pl(px(geometry::CARD_PADDING_LEFT))
                .rounded(px(7.0))
                .bg(p.menu_surface_fill)
                .shadow(cx.theme().elevation_soft(p.alias_border_l1))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(geometry::HEADER_GAP))
                        .child(
                            icon("branch-outline")
                                .size(14.0)
                                .color(p.alias_label_tertiary),
                        )
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(copy(&self.locale, "restoration.title")),
                        )
                        .child(
                            div()
                                .font_family("JetBrains Mono, Menlo, monospace")
                                .text_size(px(12.0))
                                .text_color(p.alias_label_tertiary)
                                .child(self.created.branch.clone()),
                        ),
                )
                .child(steps_element(
                    &restoration_steps(&self.locale),
                    phase,
                    false,
                    cx,
                ));
        }

        let note_key = match self.missing.branch_exists {
            None => "missing.unknown",
            Some(true) => "missing.kept",
            Some(false) => "missing.recreated",
        };
        let note = copy_values(&self.locale, note_key, &[("branch", &self.created.branch)]);
        let restore = self.restore.clone();
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(geometry::CARD_GAP))
            .pt(px(geometry::CARD_PADDING_TOP))
            .pr(px(geometry::CARD_PADDING_RIGHT))
            .pb(px(geometry::CARD_PADDING_BOTTOM))
            .pl(px(geometry::CARD_PADDING_LEFT))
            .rounded(px(7.0))
            .bg(p.menu_surface_fill)
            .shadow(cx.theme().elevation_soft(p.alias_border_l1))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(geometry::HEADER_GAP))
                    .child(
                        icon("warning-triangle-outline")
                            .size(14.0)
                            .color(p.alias_state_warn_primary),
                    )
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(copy(&self.locale, "missing.title")),
                    )
                    .child(
                        div()
                            .font_family("JetBrains Mono, Menlo, monospace")
                            .text_size(px(12.0))
                            .text_color(p.alias_label_tertiary)
                            .child(self.created.branch.clone()),
                    ),
            )
            .child(
                div()
                    .ml(px(22.0))
                    .text_size(px(geometry::SMALL_FONT_SIZE))
                    .line_height(px(geometry::SMALL_LINE_HEIGHT))
                    .text_color(p.alias_label_secondary)
                    .child(note),
            );
        if self.waiting {
            card = card.child(
                div()
                    .ml(px(22.0))
                    .text_size(px(geometry::SMALL_FONT_SIZE))
                    .line_height(px(geometry::SMALL_LINE_HEIGHT))
                    .text_color(p.alias_label_secondary)
                    .child(copy(&self.locale, "missing.waiting")),
            );
        }
        if let Some(error) = &self.error {
            card = card.child(
                div()
                    .ml(px(22.0))
                    .max_h(px(geometry::MESSAGE_MAX_HEIGHT))
                    .id("missing-error-scroll")
                    .overflow_y_scroll()
                    .text_size(px(geometry::SMALL_FONT_SIZE))
                    .line_height(px(geometry::SMALL_LINE_HEIGHT))
                    .text_color(p.alias_state_error_primary)
                    .child(error.clone()),
            );
        }
        card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(4.0))
                .min_h(px(geometry::FOOTER_MIN_HEIGHT))
                .child(small_primary_button(
                    "missing-restore",
                    copy(&self.locale, "missing.restore"),
                    Some(Rc::new(move || restore())),
                    cx,
                ))
                .child(small_ghost_button(
                    "missing-leave",
                    copy(&self.locale, "missing.leave"),
                    Some(self.leave.clone()),
                    cx,
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeWorktreeFailure, WorktreeCreationPhase};

    fn worktree() -> ForgePanelWorktree {
        ForgePanelWorktree {
            editable: true,
            blocker: None,
            name_prefix: "session/".into(),
            request: None,
            created: None,
            creation: None,
            failure: None,
            missing: None,
            restoration: None,
            waiting: None,
        }
    }

    #[test]
    fn creation_precedence_is_running_failure_stopped() {
        let mut tree = worktree();
        assert_eq!(creation_of(&tree), None);
        tree.waiting = Some(ForgeWorktreeWaiting::Creation);
        assert_eq!(creation_of(&tree).unwrap().state, CreationState::Stopped);
        tree.failure = Some(ForgeWorktreeFailure {
            branch: Some("b".into()),
            from: Some("refs/heads/main".into()),
            fetch: true,
            phase: WorktreeCreationPhase::Fetch,
            message: "taken".into(),
            exists: true,
        });
        let failed = creation_of(&tree).unwrap();
        assert_eq!(failed.state, CreationState::Failed);
        assert_eq!(failed.phase, Phase::Fetch);
    }

    #[test]
    fn fetch_step_only_for_remote_fetch() {
        let creation = CreationView {
            state: CreationState::Running,
            phase: Phase::Fetch,
            branch: Some("b".into()),
            from: Some("refs/remotes/o/main".into()),
            fetch: true,
            message: None,
            exists: false,
            held: false,
        };
        let steps = creation_steps(&creation, "en");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].phase, Phase::Fetch);
        assert!(steps[0].label.contains("o/main") || steps[0].label.contains("main"));
    }

    #[test]
    fn waiting_action_order_matches_source() {
        let creation = CreationView {
            state: CreationState::Failed,
            phase: Phase::Prepare,
            branch: Some("b".into()),
            from: None,
            fetch: false,
            message: Some("exists".into()),
            exists: true,
            held: false,
        };
        let actions = waiting_actions(&creation, true, "en");
        assert_eq!(actions[0].key, "rename");
        assert_eq!(actions[1].key, "retry");
    }
}
