//! Worktree creation/restoration progress card: exact state derivation plus
//! its native GPUI render adapter.

use std::sync::Arc;

use dsh_ui_prelude::gpui::{self, AnyElement, App, Context, SharedString, Window, div, prelude::*};
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon, px};
use futures::future::BoxFuture;

use crate::units::u044::branch_name::branch_label;
use crate::units::u044::types::{
    ForgeMissingWorktree, ForgePanelWorktree, ForgeWorktreeCreation, ForgeWorktreeFailure,
    ForgeWorktreeRestoration, ForgeWorktreeWaiting, WorktreeCreationPhase,
    WorktreeRestorationPhase,
};

use super::copy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Done,
    Running,
    Waiting,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Fetch,
    Prepare,
    Checkout,
}

impl From<WorktreeCreationPhase> for Phase {
    fn from(value: WorktreeCreationPhase) -> Self {
        match value {
            WorktreeCreationPhase::Fetch => Self::Fetch,
            WorktreeCreationPhase::Prepare => Self::Prepare,
            WorktreeCreationPhase::Checkout => Self::Checkout,
        }
    }
}

impl From<WorktreeRestorationPhase> for Phase {
    fn from(value: WorktreeRestorationPhase) -> Self {
        match value {
            WorktreeRestorationPhase::Prepare => Self::Prepare,
            WorktreeRestorationPhase::Checkout => Self::Checkout,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub phase: Phase,
    pub label: String,
}

pub type StepList = Vec<Step>;

/// State of `phase` when `current` is the attempt's phase.
pub fn step_state(steps: &[Step], current: Phase, failed: bool, phase: Phase) -> StepState {
    let at = steps.iter().position(|step| step.phase == current);
    let index = steps.iter().position(|step| step.phase == phase);
    if index == at {
        if failed {
            StepState::Failed
        } else {
            StepState::Running
        }
    } else if index < at {
        StepState::Done
    } else {
        StepState::Waiting
    }
}

/// Steps of a creation, including the fetch step only for a remote base it fetches.
pub fn creation_steps(creation: &CreationView, locale: &str) -> StepList {
    let from = creation.from.as_deref().map(branch_label);
    let mut steps = Vec::new();
    if creation.fetch
        && let Some(from) = from
    {
        steps.push(Step {
            phase: Phase::Fetch,
            label: copy::text(locale, "creation.fetch", &[("branch", from)]),
        });
    }
    steps.push(Step {
        phase: Phase::Prepare,
        label: copy::copy(locale, "creation.prepare"),
    });
    steps.push(Step {
        phase: Phase::Checkout,
        label: copy::copy(locale, "creation.checkout"),
    });
    steps
}

pub fn restoration_steps(locale: &str) -> StepList {
    vec![
        Step {
            phase: Phase::Prepare,
            label: copy::copy(locale, "restoration.prepare"),
        },
        Step {
            phase: Phase::Checkout,
            label: copy::copy(locale, "creation.checkout"),
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreationState {
    Running,
    Failed,
    Stopped,
}

/// One creation as the card shows it: the running attempt, or the failed or
/// stopped one a message waits after.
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

impl CreationView {
    fn running(creation: &ForgeWorktreeCreation) -> Self {
        Self {
            state: CreationState::Running,
            phase: creation.phase.into(),
            branch: Some(creation.branch.clone()),
            from: creation.from.clone(),
            fetch: creation.fetch,
            message: None,
            exists: false,
            held: creation.held,
        }
    }

    fn failed(failure: &ForgeWorktreeFailure) -> Self {
        Self {
            state: CreationState::Failed,
            phase: failure.phase.into(),
            branch: failure.branch.clone(),
            from: failure.from.clone(),
            fetch: failure.fetch,
            message: Some(failure.message.clone()),
            exists: failure.exists,
            held: false,
        }
    }
}

/// The running attempt, else the failed or stopped one a message waits after.
pub fn creation_of(worktree: &ForgePanelWorktree) -> Option<CreationView> {
    if let Some(creation) = &worktree.creation {
        return Some(CreationView::running(creation));
    }
    if worktree.waiting != Some(ForgeWorktreeWaiting::Creation) {
        return None;
    }
    if let Some(failure) = &worktree.failure {
        return Some(CreationView::failed(failure));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitingAction {
    RetryFetch,
    RetryFetched,
    Rename,
}

/// Buttons of a failed or stopped attempt before withdrawing, in visual order.
pub fn waiting_actions(creation: &CreationView, named: bool) -> Vec<WaitingAction> {
    if creation.state == CreationState::Failed && creation.phase == Phase::Fetch {
        vec![WaitingAction::RetryFetch, WaitingAction::RetryFetched]
    } else if creation.state == CreationState::Failed && creation.exists && named {
        vec![WaitingAction::Rename, WaitingAction::RetryFetch]
    } else {
        vec![WaitingAction::RetryFetch]
    }
}

pub type WorktreeRequestResultFuture = BoxFuture<'static, WorktreeRequestResult>;
pub type RestoreFuture = BoxFuture<'static, Result<Option<String>, String>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeRequestResult {
    Accepted,
    InvalidName,
    BranchExists,
    Failed,
}

/// Injected actions of the card. These are plain callbacks, matching the web
/// inject face while staying independent of the host service implementation.
#[derive(Clone, Default)]
pub struct WorktreeProgressActions {
    pub stop: Option<Arc<dyn Fn() + Send + Sync>>,
    pub retry: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    pub withdraw: Option<Arc<dyn Fn() + Send + Sync>>,
    pub request: Option<
        Arc<dyn Fn(Option<String>, Option<String>) -> WorktreeRequestResultFuture + Send + Sync>,
    >,
    pub restore: Option<Arc<dyn Fn() -> RestoreFuture + Send + Sync>>,
    pub leave: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub(crate) fn small_button(
    id: impl Into<gpui::ElementId>,
    label: impl IntoElement,
    primary: bool,
    action: Option<impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let palette = cx.theme().palette;
    let mut button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(if primary {
            palette.alias_label_primary_foreground
        } else {
            palette.alias_label_primary
        })
        .bg(if primary {
            palette.alias_button_primary_fill.into()
        } else {
            gpui::transparent_black()
        })
        .child(label);
    if !primary {
        button = button.border(px(0.5)).border_color(palette.alias_border_l3);
    }
    match action {
        Some(action) => button
            .cursor_pointer()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| {
                style.bg(if primary {
                    palette.alias_button_primary_hover
                } else {
                    palette.alias_interactive_bg_hover
                })
            })
            .on_click(action),
        None => button.opacity(0.45),
    }
}

fn step_icon(state: StepState, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    match state {
        StepState::Done => icon("check-outline")
            .size(14.0)
            .color(palette.alias_state_success_primary)
            .into_any_element(),
        StepState::Running => div()
            .flex_none()
            .size(px(14.0))
            .rounded_full()
            .border(px(1.5))
            .border_color(palette.alias_state_business_primary)
            .bg(palette.alias_state_business_primary)
            .into_any_element(),
        StepState::Failed => icon("close-outline")
            .size(14.0)
            .color(palette.alias_state_error_primary)
            .into_any_element(),
        StepState::Waiting => div()
            .flex_none()
            .size(px(14.0))
            .rounded_full()
            .border(px(1.5))
            .border_color(palette.alias_label_dimmed)
            .into_any_element(),
    }
}

fn steps_element(steps: &[Step], phase: Phase, failed: bool, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .pl(px(22.0))
        .children(steps.iter().map(|step| {
            let state = step_state(steps, phase, failed, step.phase);
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_h(px(24.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(match state {
                    StepState::Running => palette.alias_label_primary,
                    StepState::Failed => palette.alias_state_error_primary,
                    _ => palette.alias_label_secondary,
                })
                .child(step_icon(state, cx))
                .child(SharedString::from(step.label.clone()))
        }))
        .into_any_element()
}

fn details_element(creation: &CreationView, locale: &str, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    let mut rows = div()
        .ml(px(22.0))
        .mt(px(2.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .text_size(px(12.0))
        .line_height(px(18.0));
    let row = |name: String, value: String, error: bool| {
        div()
            .flex()
            .gap(px(12.0))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.alias_label_tertiary)
                    .child(SharedString::from(name)),
            )
            .child(
                div()
                    .min_w_0()
                    .font_family(cx.theme().typography.code_family.clone())
                    .text_color(if error {
                        palette.alias_state_error_primary
                    } else {
                        palette.alias_label_secondary
                    })
                    .child(SharedString::from(value)),
            )
    };
    if let Some(branch) = &creation.branch {
        rows = rows.child(row(
            copy::copy(locale, "creation.branch"),
            branch.clone(),
            false,
        ));
    }
    rows = rows.child(row(
        copy::copy(locale, "creation.base"),
        creation
            .from
            .as_deref()
            .map(|reference| branch_label(reference).to_string())
            .unwrap_or_else(|| copy::copy(locale, "creation.head")),
        false,
    ));
    if let Some(message) = &creation.message {
        rows = rows.child(row(
            copy::copy(locale, "creation.error"),
            message.clone(),
            true,
        ));
    }
    rows.into_any_element()
}

/// Native worktree progress card. The host updates `worktree`; local disclosure
/// and restore-in-flight state mirror the React component's local state.
pub struct WorktreeProgressView {
    pub worktree: ForgePanelWorktree,
    pub actions: WorktreeProgressActions,
    pub locale: String,
    details_open: bool,
    renaming: bool,
    restoring: bool,
    restore_error: Option<String>,
    focus: gpui::FocusHandle,
}

impl WorktreeProgressView {
    pub fn new(
        worktree: ForgePanelWorktree,
        actions: WorktreeProgressActions,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            worktree,
            actions,
            locale: locale.into(),
            details_open: false,
            renaming: false,
            restoring: false,
            restore_error: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn set_worktree(&mut self, worktree: ForgePanelWorktree, cx: &mut Context<Self>) {
        self.worktree = worktree;
        cx.notify();
    }

    fn creation_card(&self, creation: &CreationView, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette;
        let locale = self.locale.clone();
        let running = creation.state == CreationState::Running;
        let failed = creation.state == CreationState::Failed;
        let title_key = match creation.state {
            CreationState::Running => "creation.title",
            CreationState::Failed => "creation.failed",
            CreationState::Stopped => "creation.stopped",
        };
        let title = copy::copy(&locale, title_key);
        let request_name = self
            .worktree
            .request
            .as_ref()
            .and_then(|request| request.name.clone());
        let named = request_name.is_some();
        let mut card = div()
            .w_full()
            .max_w(px(720.0))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(6.0))
            .rounded(px(8.0))
            .bg(palette.menu_surface_fill)
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(palette.alias_label_primary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        icon("branch-outline")
                            .size(14.0)
                            .color(palette.alias_label_tertiary),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(title),
                    )
                    .children(creation.branch.iter().map(|branch| {
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(cx.theme().typography.code_family.clone())
                            .text_size(px(12.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(SharedString::from(branch.clone()))
                    })),
            );
        if creation.state != CreationState::Stopped {
            card = card.child(steps_element(
                &creation_steps(creation, &locale),
                creation.phase,
                failed,
                cx,
            ));
        }
        if self.details_open || failed {
            card = card.child(details_element(creation, &locale, cx));
        }
        if !running {
            card = card.child(
                div()
                    .ml(px(22.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_label_secondary)
                    .child(copy::copy(&locale, "creation.waiting")),
            );
        }
        let mut footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .min_h(px(28.0));
        if running {
            let chevron = if self.details_open {
                icon("chevron-down-outline").size(12.0)
            } else {
                icon("chevron-right-outline").size(12.0)
            };
            footer = footer.child(
                div()
                    .id("forge-creation-details")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(28.0))
                    .px(px(6.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(palette.alias_label_tertiary)
                    .hover(move |style| {
                        style
                            .bg(palette.alias_interactive_bg_hover)
                            .text_color(palette.alias_label_secondary)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.details_open = !this.details_open;
                        cx.notify();
                    }))
                    .child(chevron.color(palette.alias_label_tertiary))
                    .child(copy::copy(&locale, "creation.details")),
            );
        } else {
            let mut buttons = div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(4.0))
                .ml_auto();
            for action in waiting_actions(creation, named) {
                match action {
                    WaitingAction::RetryFetch => {
                        let retry = self.actions.retry.clone();
                        buttons = buttons.child(small_button(
                            "forge-retry-fetch",
                            copy::copy(&locale, "creation.retry"),
                            true,
                            retry.map(|retry| {
                                move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| retry(true)
                            }),
                            cx,
                        ));
                    }
                    WaitingAction::RetryFetched => {
                        let retry = self.actions.retry.clone();
                        buttons = buttons.child(small_button(
                            "forge-retry-fetched",
                            copy::copy(&locale, "creation.useFetched"),
                            false,
                            retry.map(|retry| {
                                move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| {
                                    retry(false)
                                }
                            }),
                            cx,
                        ));
                    }
                    WaitingAction::Rename => {
                        buttons = buttons.child(small_button(
                            "forge-rename",
                            copy::copy(&locale, "creation.rename"),
                            true,
                            Some(cx.listener(|this, _, _, cx| {
                                this.renaming = true;
                                cx.notify();
                            })),
                            cx,
                        ));
                    }
                }
            }
            let withdraw = self.actions.withdraw.clone();
            buttons = buttons.child(small_button(
                "forge-withdraw",
                copy::copy(&locale, "creation.skip"),
                false,
                withdraw.map(|withdraw| {
                    move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| withdraw()
                }),
                cx,
            ));
            footer = footer.child(buttons);
        }
        if creation.held {
            let stop = self.actions.stop.clone();
            footer = footer.child(small_button(
                "forge-stop-creation",
                copy::copy(&locale, "creation.cancel"),
                false,
                stop.map(|stop| move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| stop()),
                cx,
            ));
        }
        card.child(footer).into_any_element()
    }

    fn missing_card(
        &self,
        created: &crate::units::u044::types::ForgeSessionWorktree,
        missing: &ForgeMissingWorktree,
        restoration: Option<&ForgeWorktreeRestoration>,
        waiting: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let locale = self.locale.clone();
        let phase = restoration
            .map(|restoration| Phase::from(restoration.phase))
            .or(self.restoring.then_some(Phase::Prepare));
        if let Some(phase) = phase {
            return div()
                .w_full()
                .max_w(px(720.0))
                .mx_auto()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(12.0))
                .pt(px(10.0))
                .pb(px(6.0))
                .rounded(px(8.0))
                .bg(palette.menu_surface_fill)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            icon("branch-outline")
                                .size(14.0)
                                .color(palette.alias_label_tertiary),
                        )
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(copy::copy(&locale, "restoration.title")),
                        )
                        .child(
                            div()
                                .font_family(cx.theme().typography.code_family.clone())
                                .text_size(px(12.0))
                                .text_color(palette.alias_label_tertiary)
                                .child(SharedString::from(created.branch.clone())),
                        ),
                )
                .child(steps_element(&restoration_steps(&locale), phase, false, cx))
                .into_any_element();
        }
        let note_key = match missing.branch_exists {
            None => "missing.unknown",
            Some(true) => "missing.kept",
            Some(false) => "missing.recreated",
        };
        let restore = self.actions.restore.clone();
        let leave = self.actions.leave.clone();
        let mut card = div()
            .w_full()
            .max_w(px(720.0))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(6.0))
            .rounded(px(8.0))
            .bg(palette.menu_surface_fill)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        icon("branch-outline")
                            .size(14.0)
                            .color(palette.alias_state_warn_primary),
                    )
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(copy::copy(&locale, "missing.title")),
                    )
                    .child(
                        div()
                            .font_family(cx.theme().typography.code_family.clone())
                            .text_size(px(12.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(SharedString::from(created.branch.clone())),
                    ),
            )
            .child(
                div()
                    .ml(px(22.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_label_secondary)
                    .child(copy::text(
                        &locale,
                        note_key,
                        &[("branch", created.branch.clone())],
                    )),
            );
        if waiting {
            card = card.child(
                div()
                    .ml(px(22.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_label_secondary)
                    .child(copy::copy(&locale, "missing.waiting")),
            );
        }
        if let Some(error) = &self.restore_error {
            card = card.child(
                div()
                    .ml(px(22.0))
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_state_error_primary)
                    .child(SharedString::from(error.clone())),
            );
        }
        card.child(
            div().flex().justify_end().gap(px(4.0)).child(
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(small_button(
                        "forge-restore-missing",
                        copy::copy(&locale, "missing.restore"),
                        true,
                        restore.map(|restore| {
                            cx.listener(move |this, _, _, cx| {
                                this.restoring = true;
                                this.restore_error = None;
                                let future = restore();
                                cx.spawn(async move |this, cx| {
                                    let outcome = future.await;
                                    let _ = this.update(cx, |this, cx| {
                                        this.restoring = false;
                                        match outcome {
                                            Ok(failure) => this.restore_error = failure,
                                            Err(error) => this.restore_error = Some(error),
                                        }
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })
                        }),
                        cx,
                    ))
                    .child(small_button(
                        "forge-leave-missing",
                        copy::copy(&locale, "missing.leave"),
                        false,
                        leave.map(|leave| {
                            move |_: &gpui::ClickEvent, _: &mut Window, _: &mut App| leave()
                        }),
                        cx,
                    )),
            ),
        )
        .into_any_element()
    }
}

impl Render for WorktreeProgressView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let creation = creation_of(&self.worktree);
        let mut dock = div()
            .id("forge-worktree-progress")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .w_full()
            .flex()
            .flex_col();
        if let Some(creation) = creation {
            dock = dock.child(self.creation_card(&creation, cx));
        } else if self.worktree.missing.is_some()
            && let (Some(missing), Some(created)) = (&self.worktree.missing, &self.worktree.created)
        {
            dock = dock.child(self.missing_card(
                created,
                missing,
                self.worktree.restoration.as_ref(),
                self.worktree.waiting == Some(ForgeWorktreeWaiting::Restoration),
                cx,
            ));
        }
        dock
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{
        ForgeWorktreeCreation, ForgeWorktreeFailure, ForgeWorktreeRequest, WorktreeCreationPhase,
    };

    fn empty_worktree() -> ForgePanelWorktree {
        ForgePanelWorktree {
            editable: true,
            blocker: None,
            name_prefix: "dsh/".into(),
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
    fn step_states_follow_order_and_failure() {
        let steps = vec![
            Step {
                phase: Phase::Fetch,
                label: "fetch".into(),
            },
            Step {
                phase: Phase::Prepare,
                label: "prepare".into(),
            },
            Step {
                phase: Phase::Checkout,
                label: "checkout".into(),
            },
        ];
        assert_eq!(
            step_state(&steps, Phase::Prepare, false, Phase::Fetch),
            StepState::Done
        );
        assert_eq!(
            step_state(&steps, Phase::Prepare, false, Phase::Prepare),
            StepState::Running
        );
        assert_eq!(
            step_state(&steps, Phase::Prepare, true, Phase::Prepare),
            StepState::Failed
        );
        assert_eq!(
            step_state(&steps, Phase::Prepare, false, Phase::Checkout),
            StepState::Waiting
        );
    }

    #[test]
    fn creation_prefers_running_then_failure_only_while_waiting() {
        let mut tree = empty_worktree();
        assert!(creation_of(&tree).is_none());
        tree.failure = Some(ForgeWorktreeFailure {
            branch: Some("x".into()),
            from: Some("refs/remotes/origin/main".into()),
            fetch: true,
            phase: WorktreeCreationPhase::Fetch,
            message: "no".into(),
            exists: false,
        });
        assert!(creation_of(&tree).is_none());
        tree.waiting = Some(ForgeWorktreeWaiting::Creation);
        let view = creation_of(&tree).expect("failed creation");
        assert_eq!(view.state, CreationState::Failed);
        assert_eq!(view.message.as_deref(), Some("no"));
        tree.creation = Some(ForgeWorktreeCreation {
            phase: WorktreeCreationPhase::Checkout,
            branch: "x".into(),
            from: None,
            fetch: false,
            held: true,
        });
        assert_eq!(
            creation_of(&tree).expect("running").state,
            CreationState::Running
        );
    }

    #[test]
    fn stopped_creation_uses_open_request_base() {
        let mut tree = empty_worktree();
        tree.waiting = Some(ForgeWorktreeWaiting::Creation);
        tree.request = Some(ForgeWorktreeRequest {
            from: Some("refs/heads/main".into()),
            name: Some("x".into()),
        });
        let creation = creation_of(&tree).expect("stopped");
        assert_eq!(creation.state, CreationState::Stopped);
        assert_eq!(creation.from.as_deref(), Some("refs/heads/main"));
    }

    #[test]
    fn waiting_actions_follow_failure_shape() {
        let mut creation = CreationView {
            state: CreationState::Failed,
            phase: Phase::Fetch,
            branch: None,
            from: None,
            fetch: true,
            message: None,
            exists: false,
            held: false,
        };
        assert_eq!(
            waiting_actions(&creation, false),
            vec![WaitingAction::RetryFetch, WaitingAction::RetryFetched]
        );
        creation.phase = Phase::Prepare;
        creation.exists = true;
        assert_eq!(
            waiting_actions(&creation, true),
            vec![WaitingAction::Rename, WaitingAction::RetryFetch]
        );
        creation.exists = false;
        assert_eq!(
            waiting_actions(&creation, true),
            vec![WaitingAction::RetryFetch]
        );
    }
}
