//! Settings-form chrome shared by plugin settings pages.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{self, App, ClickEvent, ElementId, SharedString, Window, prelude::*},
    metrics::radius,
    px,
};

/// The frame's copy, from the owning plugin's dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFormLabels {
    /// Shown in place of the controls while the namespace is not served.
    pub unavailable: SharedString,
    /// Shown over the controls while the document is read-only.
    pub read_only: SharedString,
    /// Shown beside the save after a save the Host did not accept.
    pub save_failed: SharedString,
    /// The save control.
    pub save: SharedString,
    /// The save control while a save is crossing the wire.
    pub saving: SharedString,
}

/// Card-level shell state consumed by the settings chrome. This mirrors the
/// oracle's `SettingsFormShell`; the form model itself is owned by the settings
/// integration lane, not this migration unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsFormShell {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
}

/// Whether the save control is blocked: clean, invalid, or already saving.
pub fn settings_save_blocked(state: SettingsFormShell) -> bool {
    !state.dirty || state.invalid || state.saving
}

/// The label shown on the save control.
pub fn settings_save_label<'a>(
    state: SettingsFormShell,
    labels: &'a SettingsFormLabels,
) -> &'a SharedString {
    if state.saving {
        &labels.saving
    } else {
        &labels.save
    }
}

/// Owner-held unmount guard. GPUI render values are consumed every frame, so
/// element destruction cannot represent React component lifetime. The host that
/// owns the settings form stores this guard in the same entity/seat; removing or
/// dropping that owner drops the guard and invokes the latest discard callback,
/// matching the oracle's unmount effect.
pub struct SettingsFormDiscardGuard {
    on_discard: Option<Rc<dyn Fn()>>,
}

impl SettingsFormDiscardGuard {
    pub fn new(on_discard: impl Fn() + 'static) -> Self {
        Self {
            on_discard: Some(Rc::new(on_discard)),
        }
    }

    /// Replace the callback before drop. React's `discard.current = props.onDiscard`
    /// means only the latest callback runs.
    pub fn set_discard(&mut self, on_discard: impl Fn() + 'static) {
        self.on_discard = Some(Rc::new(on_discard));
    }
}

impl Drop for SettingsFormDiscardGuard {
    fn drop(&mut self) {
        if let Some(discard) = self.on_discard.take() {
            discard();
        }
    }
}

/// Controlled settings-form component.
pub struct SettingsForm {
    id: ElementId,
    labels: SettingsFormLabels,
    state: SettingsFormShell,
    on_save: Rc<dyn Fn(&mut Window, &mut App)>,
    on_discard: Rc<dyn Fn()>,
    children: Vec<gpui::AnyElement>,
}

impl SettingsForm {
    pub fn new(
        id: impl Into<ElementId>,
        labels: SettingsFormLabels,
        state: SettingsFormShell,
        on_save: impl Fn(&mut Window, &mut App) + 'static,
        on_discard: impl Fn() + 'static,
        children: Vec<gpui::AnyElement>,
    ) -> Self {
        Self {
            id: id.into(),
            labels,
            state,
            on_save: Rc::new(on_save),
            on_discard: Rc::new(on_discard),
            children,
        }
    }

    /// Build the owner-held guard for this form's current discard callback.
    pub fn discard_guard(&self) -> SettingsFormDiscardGuard {
        let callback = self.on_discard.clone();
        SettingsFormDiscardGuard {
            on_discard: Some(callback),
        }
    }
}

impl RenderOnce for SettingsForm {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.theme().palette;
        let state = self.state;
        if !state.available {
            return div()
                .id(self.id)
                .mb(px(12.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.alias_label_tertiary)
                .child(self.labels.unavailable.clone())
                .into_any_element();
        }

        let blocked = settings_save_blocked(state);
        let failed = state.failed.then(|| {
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.alias_state_error_primary)
                .child(self.labels.save_failed.clone())
                .into_any_element()
        });
        let on_save = self.on_save.clone();
        let save_label = settings_save_label(state, &self.labels).clone();
        let mut save = div()
            .id("settings-form-save")
            .px(px(14.))
            .py(px(5.))
            .rounded(px(radius::MD))
            .text_size(px(13.))
            .line_height(px(19.5))
            .bg(p.alias_label_primary)
            .text_color(p.alias_bg_layer_3)
            .child(save_label);
        if blocked {
            save = save.opacity(0.4);
        } else {
            save = save.cursor_pointer().tab_index(0).focus_ring(cx).on_click(
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    on_save(window, cx);
                },
            );
        }

        let mut form = div()
            .id(self.id)
            .flex()
            .flex_col()
            .children((!state.writable).then(|| {
                div()
                    .mb(px(12.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_label_tertiary)
                    .child(self.labels.read_only.clone())
                    .into_any_element()
            }))
            .children(self.children);
        form = form.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .pt(px(16.))
                .children(failed)
                .child(save),
        );
        form.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_block_rule_matches_shell_oracle() {
        let mut state = SettingsFormShell {
            available: true,
            writable: true,
            dirty: true,
            ..Default::default()
        };
        assert!(!settings_save_blocked(state));
        state.invalid = true;
        assert!(settings_save_blocked(state));
        state.invalid = false;
        state.saving = true;
        assert!(settings_save_blocked(state));
        state.saving = false;
        state.dirty = false;
        assert!(settings_save_blocked(state));
    }

    #[test]
    fn latest_discard_callback_runs_on_drop() {
        use std::{cell::Cell, rc::Rc};
        let first = Rc::new(Cell::new(0));
        let second = Rc::new(Cell::new(0));
        let a = first.clone();
        let mut guard = SettingsFormDiscardGuard::new(move || a.set(a.get() + 1));
        let b = second.clone();
        guard.set_discard(move || b.set(b.get() + 1));
        drop(guard);
        assert_eq!(first.get(), 0);
        assert_eq!(second.get(), 1);
    }
}
