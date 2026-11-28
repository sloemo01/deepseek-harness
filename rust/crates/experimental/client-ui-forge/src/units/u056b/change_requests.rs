//! Session-panel change-request section: sign-in status, fold behavior, expansion choices,
//! and native GPUI presentation chrome around the cards supplied by the card unit.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, Div, SharedString, Stateful};
use dsh_ui_prelude::{ActiveTheme, div, icon, px};

use super::copy::{copy, copy_values};
use super::panel::{Action, TextTip, small_outline_button};
use super::styles::forge_rows as geometry;
use crate::units::u044::types::{
    ForgePanelChangeRequest, ForgePanelState, ForgeReadiness, ForgeReadinessState,
};

/// Cards the list shows before its fold control holds the rest back.
pub const FOLD_LIMIT: usize = 3;

/// Sign-in the repository's host still needs before its change requests show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInNeed {
    pub host: String,
    pub readiness: ForgeReadiness,
}

/// Exactly the visibility predicate of the TypeScript section.
pub fn sign_in_need_of(state: &ForgePanelState) -> Option<SignInNeed> {
    let repository = state.repository.as_ref()?;
    let readiness = state.readiness.as_ref()?;
    if readiness.state == ForgeReadinessState::Ready {
        return None;
    }
    Some(SignInNeed {
        host: repository.host.clone(),
        readiness: readiness.clone(),
    })
}

/// Whether the section renders at all.
pub fn section_visible(state: Option<&ForgePanelState>) -> bool {
    let Some(state) = state else { return false };
    sign_in_need_of(state).is_some() || !state.change_requests.is_empty()
}

/// Default expansion: exactly one bound change request starts expanded.
pub fn default_expanded(entries: &[ForgePanelChangeRequest]) -> HashSet<String> {
    entries
        .iter()
        .take(usize::from(entries.len() == 1))
        .map(|entry| entry.url.clone())
        .collect()
}

/// Resolve a card's effective expansion from the per-Session choices and defaults.
pub fn expanded_choice(
    chosen: &HashMap<String, bool>,
    defaults: &HashSet<String>,
    url: &str,
) -> bool {
    chosen
        .get(url)
        .copied()
        .unwrap_or_else(|| defaults.contains(url))
}

/// Entries shown for the fold state, preserving host order.
pub fn shown_entries<'a>(
    entries: &'a [ForgePanelChangeRequest],
    unfolded: bool,
) -> &'a [ForgePanelChangeRequest] {
    if entries.len() > FOLD_LIMIT && !unfolded {
        &entries[..FOLD_LIMIT]
    } else {
        entries
    }
}

pub fn foldable(count: usize) -> bool {
    count > FOLD_LIMIT
}

/// Localized fold-control label for the current state.
pub fn fold_label(locale: &str, count: usize, unfolded: bool) -> String {
    if unfolded {
        copy(locale, "fold.less")
    } else {
        copy_values(
            locale,
            "fold.more",
            &[("count", &(count.saturating_sub(FOLD_LIMIT)).to_string())],
        )
    }
}

/// Count rendered beside the section title; zero hides the control.
pub fn change_requests_actions(count: usize, cx: &App) -> Option<impl IntoElement> {
    if count == 0 {
        return None;
    }
    let p = cx.theme().palette;
    Some(
        div()
            .text_size(px(11.0))
            .line_height(px(12.0))
            .text_color(p.alias_label_tertiary)
            .child(count.to_string()),
    )
}

/// Status row above the cards while the host cannot serve change requests yet.
pub fn sign_in_row(
    need: &SignInNeed,
    locale: &str,
    copy_text: Rc<dyn Fn(&str)>,
    show_reason: Option<Action>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let unavailable = need.readiness.state == ForgeReadinessState::Unavailable;
    let command = if unavailable {
        None
    } else {
        need.readiness
            .sign_in
            .as_ref()
            .map(|signin| signin.command.clone())
    };
    let title_key = if unavailable {
        "signin.unavailable"
    } else {
        "signin.title"
    };
    let title = copy_values(locale, title_key, &[("host", &need.host)]);
    let mut row = div()
        .id("forge-signin")
        .flex()
        .items_center()
        .min_h(px(28.0))
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap(px(8.0))
                .min_w(px(0.0))
                .child(
                    icon("warning-triangle-outline")
                        .size(16.0)
                        .color(p.alias_state_warn_primary),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .overflow_hidden()
                                .text_size(px(13.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_state_warn_primary)
                                .child(SharedString::from(title)),
                        )
                        .children(command.as_ref().map(|command| {
                            div()
                                .overflow_hidden()
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .font_family(gpui_font_family())
                                .text_color(p.alias_label_tertiary)
                                .child(SharedString::from(command.clone()))
                        })),
                ),
        );

    if let Some(command) = command {
        let copy_label = copy(locale, "signin.copyShort");
        let aria = copy(locale, "signin.copy");
        let copy_text = copy_text.clone();
        let copied = command.clone();
        row = row.child(
            small_outline_button(
                "forge-signin-copy",
                copy_label,
                Some(Rc::new(move || copy_text(&copied))),
                cx,
            )
            .tooltip({
                let aria = SharedString::from(aria);
                move |_, cx| cx.new(|_| TextTip(aria.clone())).into()
            }),
        );
    } else if let Some(message) = need
        .readiness
        .message
        .as_ref()
        .filter(|message| !message.is_empty())
    {
        let tip = SharedString::from(message.clone());
        let reason = div()
            .id("forge-signin-reason")
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(4.0))
            .text_color(p.alias_label_tertiary)
            .tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into())
            .child(icon("info-outline").size(16.0));
        row = row.child(if let Some(show_reason) = show_reason {
            reason
                .cursor_pointer()
                .hover(|style| style.text_color(p.alias_label_primary))
                .on_click(move |_, _, _| show_reason())
                .into_any_element()
        } else {
            reason.into_any_element()
        });
    }
    row
}

fn gpui_font_family() -> &'static str {
    "JetBrains Mono, Menlo, monospace"
}

/// Native section container. The card elements are produced by the owning card unit and
/// passed in host order; this container owns the exact 4px vertical rhythm and fold placement.
pub fn change_requests_section(
    sign_in: Option<AnyElement>,
    cards: Vec<AnyElement>,
    fold: Option<AnyElement>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(geometry::CARDS_GAP))
        .min_w(px(0.0))
        .children(sign_in)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(geometry::LIST_GAP))
                .children(cards),
        )
        .children(fold)
}

/// Fold control row. `name` is the accessible name supplied by the panel in the browser;
/// in the native tree the localized label itself is exposed through the button tooltip.
pub fn fold_control(expanded: bool, label: String, toggle: Action, cx: &App) -> impl IntoElement {
    small_outline_button(
        if expanded {
            "forge-fold-less"
        } else {
            "forge-fold-more"
        },
        label,
        Some(toggle),
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{
        BindingOrigin, ForgeCheckoutState, ForgePanelWorktree, ForgeReadinessState, ForgeRepository,
    };

    fn state(readiness: ForgeReadinessState) -> ForgePanelState {
        ForgePanelState {
            directory: "/x".into(),
            checkout: ForgeCheckoutState::Pending,
            repository: Some(ForgeRepository {
                forge: "github".into(),
                host: "github.com".into(),
                owner: "o".into(),
                name: "r".into(),
            }),
            readiness: Some(ForgeReadiness {
                state: readiness,
                message: None,
                sign_in: None,
            }),
            change_requests: vec![],
            worktree: ForgePanelWorktree {
                editable: false,
                blocker: None,
                name_prefix: String::new(),
                request: None,
                created: None,
                creation: None,
                failure: None,
                missing: None,
                restoration: None,
                waiting: None,
            },
            local: None,
        }
    }

    fn entry(url: &str) -> ForgePanelChangeRequest {
        ForgePanelChangeRequest {
            url: url.into(),
            origin: BindingOrigin::Created,
            r#ref: None,
            update: None,
            forge: None,
            snapshot: None,
            review_revision: 0,
        }
    }

    #[test]
    fn signin_ready_hides_need() {
        assert!(sign_in_need_of(&state(ForgeReadinessState::Ready)).is_none());
        assert_eq!(
            sign_in_need_of(&state(ForgeReadinessState::Unavailable))
                .unwrap()
                .host,
            "github.com"
        );
    }

    #[test]
    fn fold_shows_first_three_until_unfolded() {
        let entries = vec![entry("a"), entry("b"), entry("c"), entry("d")];
        assert_eq!(shown_entries(&entries, false).len(), 3);
        assert_eq!(shown_entries(&entries, true).len(), 4);
        assert_eq!(fold_label("en", entries.len(), false), "Show 1 more");
    }

    #[test]
    fn expansion_prefers_explicit_choice() {
        let entries = vec![entry("only")];
        let defaults = default_expanded(&entries);
        assert!(expanded_choice(&HashMap::new(), &defaults, "only"));
        let mut chosen = HashMap::new();
        chosen.insert("only".to_string(), false);
        assert!(!expanded_choice(&chosen, &defaults, "only"));
    }
}
