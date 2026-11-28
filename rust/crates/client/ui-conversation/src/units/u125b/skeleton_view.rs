//! GPUI structural adapters for the resident conversation skeleton.
//!
//! Slot rendering remains a narrow integration seam: the orchestration lane
//! supplies already-rendered slot elements, while this unit preserves the
//! oracle's resident tree, phase logic, blank-header geometry, and View area.

use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, WindowDragRegion, metrics::conversation};

use super::skeleton_model::MainPanelPhase;

/// Inputs that decide ConversationHeader chrome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversationHeaderInput {
    pub session_present: bool,
    pub blank: bool,
}

/// Render the persistent header. `leading` is `conversation.header.leading`;
/// `session_header` is `conversation.session.header` and is ignored when no
/// Session exists, leaving the exact empty 30px title row.
pub fn conversation_header(
    input: ConversationHeaderInput,
    leading: AnyElement,
    session_header: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    let palette = cx.theme().palette;
    let mut header = div()
        .id("conversation-header")
        .window_drag_region()
        .flex()
        .flex_none()
        .min_h(px(if input.blank {
            0.0
        } else {
            conversation::HEADER_MIN_HEIGHT
        }))
        .pt(px(conversation::HEADER_PADDING_TOP))
        .pl(px(conversation::HEADER_PADDING_LEFT))
        .pr(px(conversation::HEADER_PADDING_RIGHT))
        .when(!input.blank, |header| {
            header
                .border_b(px(0.5))
                .border_color(palette.alias_border_l3)
        });
    if input.blank {
        header = header.pb(px(0.0));
    }
    header
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(leading),
        )
        .child(if input.session_present {
            div()
                .flex_1()
                .min_w_0()
                .min_h(px(conversation::TITLE_ROW_MIN_HEIGHT))
                .children(session_header)
        } else {
            div()
                .flex_1()
                .min_w_0()
                .min_h(px(conversation::TITLE_ROW_MIN_HEIGHT))
        })
}

/// Render the resident main Conversation frame around header and content.
pub fn conversation_main_panel(
    phase: MainPanelPhase,
    header: AnyElement,
    content: AnyElement,
    cx: &App,
) -> impl IntoElement {
    let palette = cx.theme().palette;
    div()
        .id(gpui_element_id(phase))
        .relative()
        .flex()
        .flex_col()
        .h_full()
        .min_w_0()
        .bg(palette.alias_bg_base)
        .child(header)
        .child(content)
}

fn gpui_element_id(phase: MainPanelPhase) -> &'static str {
    match phase {
        MainPanelPhase::Settling => "conversation-root-settling",
        MainPanelPhase::Hero => "conversation-root-hero",
        MainPanelPhase::Active => "conversation-root-active",
    }
}

/// `ConversationPanel` is exactly the declared `main.conversation` renderer.
pub fn conversation_panel(conversation: AnyElement) -> AnyElement {
    conversation
}

/// `ConversationRoot` delegates to the resident main panel without changing identity.
pub fn conversation_root(
    phase: MainPanelPhase,
    header: AnyElement,
    content: AnyElement,
    cx: &App,
) -> impl IntoElement {
    conversation_main_panel(phase, header, content, cx)
}

/// Render the active Session view inside the resident view area.
pub fn default_conversation_views(show: bool, view: Option<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .when(show, |area| area.children(view))
}

/// RAII guard for `bindDraftPersistence`: construction binds and immediately
/// persists once; drop unbinds. This preserves the oracle effect ordering in a
/// native ownership form.
pub struct DraftPersistenceGuard {
    unbind: Option<Box<dyn FnOnce()>>,
}

impl DraftPersistenceGuard {
    pub fn bind(mut bind: impl FnMut() -> Box<dyn FnOnce()>, persist_draft: impl FnOnce()) -> Self {
        let unbind = bind();
        persist_draft();
        Self {
            unbind: Some(unbind),
        }
    }
}

impl Drop for DraftPersistenceGuard {
    fn drop(&mut self) {
        if let Some(unbind) = self.unbind.take() {
            unbind();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn persistence_guard_binds_persists_once_and_unbinds_on_drop() {
        let events = Rc::new(Cell::new(0));
        let bind_events = events.clone();
        let persist_events = events.clone();
        {
            let _guard = DraftPersistenceGuard::bind(
                move || {
                    bind_events.set(bind_events.get() * 10 + 1);
                    let unbind_events = bind_events.clone();
                    Box::new(move || unbind_events.set(unbind_events.get() * 10 + 3))
                },
                move || persist_events.set(persist_events.get() * 10 + 2),
            );
            assert_eq!(events.get(), 12);
        }
        assert_eq!(events.get(), 123);
    }
}
