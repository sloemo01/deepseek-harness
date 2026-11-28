//! Native presentation adapter for the composer draft editor.
//!
//! The scrollport/grow/placeholder tree follows `DraftEditor.tsx` and
//! `InputBar.module.css`. Editor storage and slot production stay behind
//! explicit values supplied by the integration lane.

use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, metrics::composer};

/// Whether the resident editable surface is both bound and editable.
/// This is the exact `contentEditable={editor !== null && editable}` rule.
pub fn composer_content_editable_state(editor_present: bool, editable: bool) -> bool {
    editor_present && editable
}

/// Effects of reconciling the shell-owned editor with the resident host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerBindingEffect {
    AttachRoot,
    DetachRoot,
    SetEditable(bool),
}

/// Native form of `ComposerContentEditable`'s two layout effects. It keeps
/// one writer for editability and detaches a replaced/removed editor before
/// attaching the next one.
#[derive(Clone, Debug, Default)]
pub struct ComposerContentEditableBinding {
    attached_editor: Option<u64>,
    editable: Option<bool>,
}

impl ComposerContentEditableBinding {
    /// Reconcile editor presence and editability, returning ordered effects.
    /// Reconcile editor identity and editability, returning ordered effects.
    /// `editor_key` is the stable cross-lane identity of the shell-owned editor;
    /// changing it detaches the previous root before attaching the replacement,
    /// exactly like React's `[editor]` layout-effect dependency.
    pub fn sync(&mut self, editor_key: Option<u64>, editable: bool) -> Vec<ComposerBindingEffect> {
        let mut effects = Vec::new();
        if self.attached_editor.is_some() && self.attached_editor != editor_key {
            effects.push(ComposerBindingEffect::DetachRoot);
            self.attached_editor = None;
            self.editable = None;
        }
        if editor_key.is_some() && self.attached_editor.is_none() {
            effects.push(ComposerBindingEffect::AttachRoot);
            self.attached_editor = editor_key;
            self.editable = None;
        }
        if self.attached_editor.is_some() && self.editable != Some(editable) {
            effects.push(ComposerBindingEffect::SetEditable(editable));
            self.editable = Some(editable);
        }
        effects
    }

    /// Unmount cleanup (`editor.setRootElement(null)` in the oracle).
    pub fn unmount(&mut self) -> Vec<ComposerBindingEffect> {
        if self.attached_editor.is_some() {
            self.attached_editor = None;
            self.editable = None;
            vec![ComposerBindingEffect::DetachRoot]
        } else {
            Vec::new()
        }
    }
}

/// Presentation values of `DraftEditor`.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftEditorPresentation {
    pub editable: bool,
    pub editor_disabled: bool,
    /// `InputState['phase'] | 'inert'`, preserved as a string for the host's
    /// input-state lane.
    pub phase: String,
    pub placeholder_text: String,
    pub workspace_trigger: bool,
    pub workspace_picker_open: bool,
    pub hint: Option<String>,
    pub show_placeholder: bool,
}

/// Render the scrollport, growth anchor, editable surface, placeholder, and
/// decorator chips. `input` is the native composer editor element produced by
/// the editor lane; `placeholder_slot` is the already-rendered placeholder
/// slot when a Session-specific plugin supplies one.
pub fn draft_editor(
    props: &DraftEditorPresentation,
    input: AnyElement,
    placeholder_slot: Option<AnyElement>,
    decorators: Vec<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    let palette = cx.theme().palette;
    let placeholder = if props.show_placeholder {
        Some(
            div()
                .absolute()
                .top(px(composer::INPUT_PADDING.0))
                .left(px(composer::INPUT_PADDING.3))
                .right(px(composer::INPUT_PADDING.1))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(palette.alias_label_caption)
                .child(placeholder_slot.unwrap_or_else(|| {
                    div()
                        .child(props.placeholder_text.clone())
                        .into_any_element()
                }))
                .into_any_element(),
        )
    } else {
        None
    };
    let hint = props.hint.as_ref().map(|hint| {
        div()
            .text_color(palette.alias_label_caption)
            .child(hint.clone())
            .into_any_element()
    });

    div()
        .id("composer-draft-scroll")
        .max_h(px(composer::TEXT_MAX_HEIGHT))
        .overflow_y_scroll()
        .mr(px(composer::SCROLL_MARGIN_RIGHT))
        .child(
            div()
                .relative()
                .child(
                    div()
                        .min_h(px(composer::INPUT_MIN_DOCKED))
                        .pt(px(composer::INPUT_PADDING.0))
                        .pr(px(composer::INPUT_PADDING.1))
                        .pb(px(composer::INPUT_PADDING.2))
                        .pl(px(composer::INPUT_PADDING.3))
                        .text_color(if props.editor_disabled {
                            palette.alias_label_tertiary
                        } else {
                            palette.alias_label_primary
                        })
                        .when(props.workspace_trigger, |surface| surface.cursor_pointer())
                        .child(input)
                        .when_some(hint, |surface, hint| surface.child(hint)),
                )
                .when_some(placeholder, |grow, placeholder| grow.child(placeholder))
                .children(decorators),
        )
}

/// DraftEditor binds no editor at all while the Workspace trigger occupies
/// the resident surface (`editor={workspaceTrigger ? null : editor}`).
pub fn draft_editor_bound_editor(editor_present: bool, workspace_trigger: bool) -> bool {
    editor_present && !workspace_trigger
}

/// Keyboard/focus facts needed by workspace-trigger adapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceTriggerState {
    /// `Some(false)` is meaningful ARIA output and differs from an absent attribute.
    pub aria_expanded: Option<bool>,
    pub tab_focusable: bool,
    pub has_popup_menu: bool,
}

/// Exact workspace-trigger ARIA/tab semantics in target-neutral form.
pub fn workspace_trigger_state(
    workspace_trigger: bool,
    picker_open: bool,
) -> WorkspaceTriggerState {
    WorkspaceTriggerState {
        aria_expanded: workspace_trigger.then_some(picker_open),
        tab_focusable: workspace_trigger,
        has_popup_menu: workspace_trigger,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_requires_bound_editor_and_editable_prop() {
        assert!(!composer_content_editable_state(false, true));
        assert!(!composer_content_editable_state(true, false));
        assert!(composer_content_editable_state(true, true));
    }

    #[test]
    fn binding_attaches_sets_editability_and_detaches_in_order() {
        let mut binding = ComposerContentEditableBinding::default();
        assert_eq!(
            binding.sync(Some(1), false),
            vec![
                ComposerBindingEffect::AttachRoot,
                ComposerBindingEffect::SetEditable(false),
            ]
        );
        assert_eq!(
            binding.sync(Some(1), true),
            vec![ComposerBindingEffect::SetEditable(true)]
        );
        assert_eq!(binding.sync(Some(1), true), Vec::new());
        assert_eq!(
            binding.sync(None, true),
            vec![ComposerBindingEffect::DetachRoot]
        );
        assert_eq!(binding.unmount(), Vec::new());
    }

    #[test]
    fn editor_replacement_detaches_before_attaching_new_editor() {
        let mut binding = ComposerContentEditableBinding::default();
        assert_eq!(
            binding.sync(Some(1), true),
            vec![
                ComposerBindingEffect::AttachRoot,
                ComposerBindingEffect::SetEditable(true),
            ]
        );
        assert_eq!(
            binding.sync(Some(2), true),
            vec![
                ComposerBindingEffect::DetachRoot,
                ComposerBindingEffect::AttachRoot,
                ComposerBindingEffect::SetEditable(true),
            ]
        );
        assert!(draft_editor_bound_editor(true, false));
        assert!(!draft_editor_bound_editor(true, true));
    }

    #[test]
    fn workspace_trigger_state_tracks_trigger_and_openness() {
        assert_eq!(
            workspace_trigger_state(true, true),
            WorkspaceTriggerState {
                aria_expanded: Some(true),
                tab_focusable: true,
                has_popup_menu: true,
            }
        );
        assert_eq!(
            workspace_trigger_state(true, false),
            WorkspaceTriggerState {
                aria_expanded: Some(false),
                tab_focusable: true,
                has_popup_menu: true,
            }
        );
        assert_eq!(
            workspace_trigger_state(false, true),
            WorkspaceTriggerState {
                aria_expanded: None,
                tab_focusable: false,
                has_popup_menu: false,
            }
        );
    }
}
