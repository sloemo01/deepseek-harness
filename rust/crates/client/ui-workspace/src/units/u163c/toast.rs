//! Keyed Workspace notices: the display mappings of `toast/register.ts`,
//! the adapter semantics of `toast/Toast.tsx`, and the native presentation
//! of the shared Toast primitive (slide-in, hold, fade, then done).

use dsh_ui_prelude::gpui;
use std::time::Duration;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        Animation, AnimationExt, App, Context, EventEmitter, IntoElement, Render, SharedString,
        Window, prelude::*, px,
    },
    icon,
};

use crate::units::u163a::locales::WorkspaceCopy;
use crate::units::u163a::model::SessionId;
use crate::units::u163b::contract::{
    RowToast, RowToastState, ShortcutForkFailure, ToastAction, ToastActionId, ToastDisplay,
    ToastTone,
};
use crate::units::u163b::styles::{radius, toast as toast_style};

/// Pure localized display mapping of one keyed notice — the business-owned
/// half of every `workspace.toast` registration. `archived_filter_visible`
/// is the viewing-store selection `(archivedFilter ?? 'default') !== 'default'`
/// that `ArchiveToastEntry` reads; the filter action only appends while the
/// filter still hides archived rows.
pub fn display_for_notice(
    notice: &RowToast,
    copy: WorkspaceCopy,
    archived_filter_visible: bool,
) -> ToastDisplay {
    match notice {
        RowToast::ReadingFailed => ToastDisplay {
            text: copy.t("toast.readingFailed").to_string(),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::SessionIdCopied => ToastDisplay {
            text: copy.t("toast.sessionIdCopied").to_string(),
            tone: ToastTone::Success,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::SessionIdCopyFailed => ToastDisplay {
            text: copy.t("toast.sessionIdCopyFailed").to_string(),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::PinFailed => ToastDisplay {
            text: copy.t("toast.pinFailed").to_string(),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::UnpinFailed => ToastDisplay {
            text: copy.t("toast.unpinFailed").to_string(),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::ArchivedNotOpenable => ToastDisplay {
            text: copy.t("toast.archivedNotOpenable").to_string(),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::DefaultWorkspaceFailed => ToastDisplay {
            text: copy.t("defaultWorkspace.failed").to_string(),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::ShortcutForkFailed { reason } => ToastDisplay {
            text: match reason {
                ShortcutForkFailure::Unavailable => copy.t("shortcut.noCompletedTurn").to_string(),
                ShortcutForkFailure::Failed => copy.t("shortcut.forkFailed").to_string(),
            },
            tone: ToastTone::Plain,
            hold_ms: None,
            actions: Vec::new(),
        },
        RowToast::CreateFailed { message } => ToastDisplay {
            text: copy
                .t_with("toast.createFailed", &[("message", message.as_str())])
                .to_string(),
            tone: ToastTone::Warning,
            hold_ms: Some(6000),
            actions: Vec::new(),
        },
        RowToast::ForkRequiresOpen { .. } => ToastDisplay {
            text: copy.t("toast.forkRequiresOpen").to_string(),
            tone: ToastTone::Warning,
            hold_ms: Some(6000),
            actions: vec![ToastAction {
                label: copy.t("toast.openForkSource").to_string(),
                prefix: None,
                action: ToastActionId::OpenForkSource,
            }],
        },
        RowToast::Archived { message, tone, .. }
        | RowToast::StoppedAndArchived { message, tone, .. } => {
            let key = match notice {
                RowToast::Archived { .. } => "toast.archived",
                _ => "toast.stoppedAndArchived",
            };
            let mut actions = vec![ToastAction {
                label: copy.t("toast.archivedUndo").to_string(),
                prefix: None,
                action: ToastActionId::UndoArchive,
            }];
            if !archived_filter_visible {
                actions.push(archive_filter_action(copy));
            }
            ToastDisplay {
                text: message.clone().unwrap_or_else(|| copy.t(key).to_string()),
                tone: match tone {
                    Some(carried) => match carried {
                        crate::units::u163b::contract::CarriedTone::Success => ToastTone::Success,
                        crate::units::u163b::contract::CarriedTone::Warning => ToastTone::Warning,
                    },
                    None => ToastTone::Success,
                },
                hold_ms: Some(6000),
                actions,
            }
        }
    }
}

/// The archive filter action of `ArchiveToastInjected::filterAction`:
/// `或`-style connective prefix plus the localized label, dismissing first.
pub fn archive_filter_action(copy: WorkspaceCopy) -> ToastAction {
    ToastAction {
        label: copy.t("toast.archivedFilter").to_string(),
        prefix: Some(copy.t("toast.archivedOr").to_string()),
        action: ToastActionId::ShowArchived,
    }
}

/// Events the overlay raises toward the business owner.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceToastEvent {
    /// The banner finished its fade; the owner unmounts (`onDone`).
    Done,
    /// One inline action was pressed; the owner dismisses first, then runs
    /// the business callback (undo, filter switch, or source opening).
    Action {
        action: ToastActionId,
        session_id: Option<SessionId>,
    },
}

impl EventEmitter<WorkspaceToastEvent> for WorkspaceToastView {}

/// Transient top-center banner: slides in, holds at full opacity, fades out,
/// then reports done so the owner can unmount it. Re-showing restarts the
/// cycle because the owner keys the occurrence by its per-show sequence.
///
/// The banner surface stays click-through; only the action texts take the
/// pointer, exactly matching the stylesheet's `pointer-events` split.
pub struct WorkspaceToastView {
    occurrence: Option<(RowToastState, ToastDisplay)>,
    copy: WorkspaceCopy,
}

impl WorkspaceToastView {
    pub fn new(copy: WorkspaceCopy, _cx: &mut Context<Self>) -> Self {
        Self {
            occurrence: None,
            copy,
        }
    }

    pub fn occurrence(&self) -> Option<&(RowToastState, ToastDisplay)> {
        self.occurrence.as_ref()
    }

    /// Show one occurrence, restarting the cycle when the sequence moves.
    /// Arms the unmount timer at `holdMs + FADE_MS`; completion calls the
    /// latest dismissal exactly once.
    pub fn show(
        &mut self,
        notice: RowToastState,
        archived_filter_visible: bool,
        cx: &mut Context<Self>,
    ) {
        let display = display_for_notice(&notice.notice, self.copy, archived_filter_visible);
        let hold = display.hold_ms.unwrap_or(toast_style::HOLD_MS_DEFAULT);
        self.occurrence = Some((notice, display));
        let total = Duration::from_millis(hold + toast_style::FADE_MS);
        let seq = self.occurrence.as_ref().map(|(state, _)| state.seq);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(total).await;
            this.update(cx, |view, cx| {
                if seq.is_some()
                    && view
                        .occurrence
                        .as_ref()
                        .is_some_and(|(state, _)| Some(state.seq) == seq)
                {
                    cx.emit(WorkspaceToastEvent::Done);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Take the notice down (`dismissToast`).
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.occurrence.take().is_some() {
            cx.notify();
        }
    }

    fn press(&mut self, action: ToastActionId, cx: &mut Context<Self>) {
        let session_id = self
            .occurrence
            .as_ref()
            .and_then(|(state, _)| match &state.notice {
                RowToast::Archived { session_id, .. }
                | RowToast::StoppedAndArchived { session_id, .. }
                | RowToast::ForkRequiresOpen { session_id } => Some(session_id.clone()),
                _ => None,
            });
        cx.emit(WorkspaceToastEvent::Action { action, session_id });
    }
}

impl Render for WorkspaceToastView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((state, display)) = self.occurrence.clone() else {
            return div().into_any_element();
        };
        let palette = cx.theme().palette;

        let leading: Option<gpui::AnyElement> = match display.tone {
            ToastTone::Success => Some(
                div()
                    .flex_none()
                    .text_color(palette.alias_state_success_primary)
                    .child(icon("check-circle-outline").size(16.0))
                    .into_any_element(),
            ),
            ToastTone::Warning => Some(
                div()
                    .flex_none()
                    .text_color(palette.alias_state_warn_label)
                    .child(icon("warning-outline").size(16.0))
                    .into_any_element(),
            ),
            ToastTone::Plain => None,
        };

        // Text and actions flow as one wrapped sentence, matching the
        // web layout's inline continuation.
        let mut sentence = div()
            .flex()
            .flex_wrap()
            .items_center()
            .min_w_0()
            .child(SharedString::from(display.text.clone()));
        for action in display.actions.clone() {
            let mut segment = div().flex().items_center();
            if let Some(prefix) = action.prefix.clone() {
                segment = segment.child(SharedString::from(prefix));
            }
            let id = action.action;
            segment = segment.child(
                div()
                    .id(SharedString::from(format!(
                        "toast-action-{}-{}",
                        state.seq, action.label
                    )))
                    .mx(px(toast_style::ACTION_MARGIN_X))
                    .cursor_pointer()
                    .text_color(palette.alias_toast_action)
                    .hover(move |style| style.opacity(toast_style::ACTION_HOVER_OPACITY))
                    .child(SharedString::from(action.label.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.press(id, cx))),
            );
            sentence = sentence.child(segment);
        }

        let viewport_width: f32 = window.viewport_size().width.into();
        let viewport_cap = (viewport_width - toast_style::VIEWPORT_MARGIN).max(0.0);
        let max_width = viewport_cap.min(toast_style::MAX_WIDTH);

        let banner = div()
            .id(SharedString::from(format!("workspace-toast-{}", state.seq)))
            .flex()
            .items_center()
            .gap(px(toast_style::GAP))
            .max_w(px(max_width))
            .px(px(toast_style::PADDING_X))
            .py(px(toast_style::PADDING_Y))
            .rounded(px(radius::LG))
            .bg(palette.alias_toast_bg)
            .text_color(palette.alias_toast_label)
            .text_size(px(toast_style::FONT))
            .line_height(px(toast_style::LINE))
            .shadow(cx.theme().elevation_prominent(palette.alias_border_l2))
            .children(leading)
            .child(sentence);

        // Slide-in (160ms ease-out, -6px travel) and the delayed fade share
        // one mounted element; reduced-motion drops the slide while the
        // opacity fade still ends the banner before the timed unmount.
        let animated = banner.with_animation(
            SharedString::from(format!("toast-in-{}", state.seq)),
            Animation::new(Duration::from_millis(toast_style::SLIDE_IN_MS))
                .with_easing(|t| 1.0 - (1.0 - t) * (1.0 - t)),
            |element, t| {
                element
                    .opacity(t)
                    .mt(px(toast_style::SLIDE_IN_OFFSET_Y * (1.0 - t)))
            },
        );

        gpui::deferred(
            gpui::anchored().child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(toast_style::TOP))
                    // Announcements never intercept clicks; only the action
                    // texts re-enable the pointer on themselves.
                    .child(animated),
            ),
        )
        .with_priority(toast_style::Z_INDEX as usize)
        .into_any_element()
    }
}

/// Dispatch behavior of `RowActionToast`: the overlay renders the latest
/// notice's keyed presentation or nothing, without interpreting the
/// business payload. The native presentation is unified, so dispatch is the
/// selection itself; this helper keeps the exact null/seq semantics visible
/// for integration tests.
pub fn select_display(
    state: Option<&RowToastState>,
    copy: WorkspaceCopy,
    archived_filter_visible: bool,
) -> Option<(u64, ToastDisplay)> {
    let state = state?;
    Some((
        state.seq,
        display_for_notice(&state.notice, copy, archived_filter_visible),
    ))
}

#[cfg(test)]
mod tests {
    use dsh_ui_prelude::Locale;

    use super::*;
    use crate::units::u163a::locales::workspace_copy;

    fn copy() -> WorkspaceCopy {
        workspace_copy(Locale::En)
    }

    #[test]
    fn simple_kinds_map_text_and_tone() {
        let cases: Vec<(RowToast, &str, ToastTone)> = vec![
            (
                RowToast::ReadingFailed,
                "toast.readingFailed",
                ToastTone::Warning,
            ),
            (
                RowToast::SessionIdCopied,
                "toast.sessionIdCopied",
                ToastTone::Success,
            ),
            (
                RowToast::SessionIdCopyFailed,
                "toast.sessionIdCopyFailed",
                ToastTone::Warning,
            ),
            (RowToast::PinFailed, "toast.pinFailed", ToastTone::Warning),
            (
                RowToast::UnpinFailed,
                "toast.unpinFailed",
                ToastTone::Warning,
            ),
            (
                RowToast::ArchivedNotOpenable,
                "toast.archivedNotOpenable",
                ToastTone::Warning,
            ),
        ];
        for (notice, key, tone) in cases {
            let display = display_for_notice(&notice, copy(), false);
            assert_eq!(display.text, copy().t(key).to_string(), "key {key}");
            assert_eq!(display.tone, tone, "key {key}");
            assert_eq!(display.hold_ms, None, "key {key}");
            assert!(display.actions.is_empty(), "key {key}");
        }
    }

    #[test]
    fn default_workspace_uses_its_own_key() {
        let display = display_for_notice(&RowToast::DefaultWorkspaceFailed, copy(), false);
        assert_eq!(
            display.text,
            copy().t("defaultWorkspace.failed").to_string()
        );
        assert_eq!(display.tone, ToastTone::Warning);
    }

    #[test]
    fn shortcut_fork_reasons_select_copy() {
        let unavailable = display_for_notice(
            &RowToast::ShortcutForkFailed {
                reason: ShortcutForkFailure::Unavailable,
            },
            copy(),
            false,
        );
        assert_eq!(
            unavailable.text,
            copy().t("shortcut.noCompletedTurn").to_string()
        );
        assert_eq!(unavailable.tone, ToastTone::Plain);
        let failed = display_for_notice(
            &RowToast::ShortcutForkFailed {
                reason: ShortcutForkFailure::Failed,
            },
            copy(),
            false,
        );
        assert_eq!(failed.text, copy().t("shortcut.forkFailed").to_string());
    }

    #[test]
    fn create_failed_carries_message_and_long_hold() {
        let display = display_for_notice(
            &RowToast::CreateFailed {
                message: "E_NO: broken".to_string(),
            },
            copy(),
            false,
        );
        assert!(display.text.contains("E_NO: broken"), "{}", display.text);
        assert_eq!(display.hold_ms, Some(6000));
        assert_eq!(display.tone, ToastTone::Warning);
    }

    #[test]
    fn fork_requires_open_carries_source_action() {
        let display = display_for_notice(
            &RowToast::ForkRequiresOpen {
                session_id: "s1".to_string(),
            },
            copy(),
            false,
        );
        assert_eq!(display.hold_ms, Some(6000));
        assert_eq!(display.actions.len(), 1);
        assert_eq!(display.actions[0].action, ToastActionId::OpenForkSource);
        assert_eq!(display.actions[0].prefix, None);
    }

    #[test]
    fn archived_defaults_success_with_undo_and_filter_actions() {
        let display = display_for_notice(
            &RowToast::Archived {
                session_id: "s1".to_string(),
                message: None,
                tone: None,
            },
            copy(),
            false,
        );
        assert_eq!(display.text, copy().t("toast.archived").to_string());
        assert_eq!(display.tone, ToastTone::Success);
        assert_eq!(display.hold_ms, Some(6000));
        assert_eq!(display.actions.len(), 2);
        assert_eq!(display.actions[0].action, ToastActionId::UndoArchive);
        assert_eq!(display.actions[1].action, ToastActionId::ShowArchived);
        assert_eq!(
            display.actions[1].prefix.as_deref(),
            Some(copy().t("toast.archivedOr").as_ref())
        );
    }

    #[test]
    fn filter_action_drops_once_archived_rows_are_visible() {
        let display = display_for_notice(
            &RowToast::Archived {
                session_id: "s1".to_string(),
                message: None,
                tone: None,
            },
            copy(),
            true,
        );
        assert_eq!(display.actions.len(), 1);
        assert_eq!(display.actions[0].action, ToastActionId::UndoArchive);
    }

    #[test]
    fn carried_message_and_tone_override_defaults() {
        let display = display_for_notice(
            &RowToast::StoppedAndArchived {
                session_id: "s1".to_string(),
                message: Some("Custom".to_string()),
                tone: Some(crate::units::u163b::contract::CarriedTone::Warning),
            },
            copy(),
            false,
        );
        assert_eq!(display.text, "Custom");
        assert_eq!(display.tone, ToastTone::Warning);
    }

    #[test]
    fn select_display_is_none_without_notice() {
        assert!(select_display(None, copy(), false).is_none());
        let state = RowToast::PinFailed.at_seq(3);
        let (seq, _) = select_display(Some(&state), copy(), false).unwrap();
        assert_eq!(seq, 3);
    }
}
