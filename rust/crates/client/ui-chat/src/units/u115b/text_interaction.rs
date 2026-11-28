//! Area-local text gestures, action ownership, dismissal, and content-relative
//! placement (`client/chat/text-interaction.ts`).
//!
//! This module is the toolkit-independent core. A GPUI adapter supplies layout
//! rectangles, hit-test ancestry, and events; placement math and ownership rules
//! remain pixel-exact with the browser implementation.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u115b::text_selection::TextSelection;

/// Trigger that opened the local interaction surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextInteractionTrigger {
    Selection,
    Contextmenu,
}

/// Currently active surface owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveTextInteraction {
    pub id: String,
    pub trigger: TextInteractionTrigger,
}

/// Area-owned surface state and its actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextInteractionBinding {
    pub active: Option<ActiveTextInteraction>,
}

/// Native hit target retained while a surface owner is active.
#[derive(Clone, Debug, PartialEq)]
pub struct TextInteractionTarget {
    pub source: String,
    pub selection: Option<TextSelection>,
    pub text: Option<String>,
    /// Content-relative point, including source scroll offsets.
    pub point: Option<InteractionPoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InteractionPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Bounds {
    pub fn width(self) -> f64 {
        self.right - self.left
    }
    pub fn height(self) -> f64 {
        self.bottom - self.top
    }
}

/// Rectangle conversion used throughout the browser oracle.
pub fn rect_bounds(left: f64, top: f64, width: f64, height: f64) -> Bounds {
    Bounds {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

pub fn intersects(a: Bounds, b: Bounds) -> bool {
    a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom
}

/// Visibility/interactivity facts for one hit-test ancestor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InteractionAncestor {
    pub hidden: bool,
    pub inert: bool,
    pub interaction_exclude: bool,
    pub display_none: bool,
    pub visibility_hidden: bool,
}

impl InteractionAncestor {
    pub fn excludes(self) -> bool {
        self.hidden
            || self.inert
            || self.interaction_exclude
            || self.display_none
            || self.visibility_hidden
    }
}

/// Availability rule shared by placement and gesture dispatch.
pub fn interaction_available(
    root_connected: bool,
    root_contains_source: bool,
    source_marked: bool,
    ancestors: &[InteractionAncestor],
    selection_contained: bool,
    selected_text_matches: bool,
) -> bool {
    root_connected
        && root_contains_source
        && source_marked
        && !ancestors.iter().copied().any(InteractionAncestor::excludes)
        && (selection_contained && selected_text_matches)
}

/// One clipping ancestor in source-to-root order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClippingFrame {
    pub bounds: Bounds,
    pub overflow_x_clips: bool,
    pub overflow_y_clips: bool,
}

/// Compute visible bounds inside the viewport, clipping ancestors, and composer seat.
pub fn visible_bounds(
    root: Bounds,
    viewport_width: f64,
    viewport_height: f64,
    clipping: &[ClippingFrame],
    composer: Option<Bounds>,
) -> Bounds {
    let mut bounds = Bounds {
        left: root.left.max(0.0),
        right: viewport_width.min(root.right),
        top: 0.0,
        bottom: viewport_height,
    };
    for frame in clipping {
        if frame.overflow_x_clips {
            bounds.left = bounds.left.max(frame.bounds.left);
            bounds.right = bounds.right.min(frame.bounds.right);
        }
        if frame.overflow_y_clips {
            bounds.top = bounds.top.max(frame.bounds.top);
            bounds.bottom = bounds.bottom.min(frame.bounds.bottom);
        }
    }
    if let Some(composer) = composer
        && composer.height() > 0.0
        && composer.right > bounds.left
        && composer.left < bounds.right
    {
        bounds.bottom = bounds.bottom.min(composer.top);
    }
    bounds
}

/// Geometry inputs needed to place the surface after it has been measured.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfacePlacementInput {
    pub visible: Bounds,
    /// Line rectangles for a selection, or the fallback source/range rectangle.
    pub rects: Vec<Bounds>,
    pub source_rect: Bounds,
    pub source_scroll_left: f64,
    pub source_scroll_top: f64,
    pub point: Option<InteractionPoint>,
    pub surface_width: f64,
    pub surface_height: f64,
    pub root_rect: Bounds,
    pub root_offset_width: f64,
    pub root_offset_height: f64,
    pub root_client_left: f64,
    pub root_client_top: f64,
    pub root_scroll_left: f64,
    pub root_scroll_top: f64,
}

/// Successful content-relative placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePlacement {
    pub left: f64,
    pub top: f64,
    pub max_width: f64,
    pub max_height: f64,
}

/// Place the interaction surface using the exact browser algorithm. `None` is
/// the hidden state: no visible anchor or an empty visible viewport.
pub fn place_text_interaction(input: &SurfacePlacementInput) -> Option<SurfacePlacement> {
    let point_x = input.point.map_or(0.0, |point| {
        input.source_rect.left + point.x - input.source_scroll_left
    });
    let point_y = input.point.map_or(0.0, |point| {
        input.source_rect.top + point.y - input.source_scroll_top
    });
    let anchor = match input.point {
        None => input
            .rects
            .iter()
            .copied()
            .find(|rect| intersects(*rect, input.visible)),
        Some(_) => Some(Bounds {
            left: point_x,
            right: point_x + 1.0,
            top: point_y,
            bottom: point_y + 1.0,
        }),
    }?;
    if !intersects(anchor, input.visible)
        || input.visible.right <= input.visible.left
        || input.visible.bottom <= input.visible.top
    {
        return None;
    }
    const GAP: f64 = 8.0;
    let x = if input.point.is_none() {
        (anchor.left.max(input.visible.left) + anchor.right.min(input.visible.right)
            - input.surface_width)
            / 2.0
    } else {
        anchor.left
    };
    let above = anchor.top - GAP - input.surface_height;
    let below = anchor.bottom + GAP;
    let preferred_y = if input.point.is_none() && above >= input.visible.top {
        above
    } else {
        below
    };
    let left = input
        .visible
        .left
        .max(x.min(input.visible.right - input.surface_width));
    let top = input
        .visible
        .top
        .max(preferred_y.min(input.visible.bottom - input.surface_height));
    let scale_x = if input.root_offset_width == 0.0 {
        1.0
    } else {
        input.root_rect.width() / input.root_offset_width
    };
    let scale_y = if input.root_offset_height == 0.0 {
        1.0
    } else {
        input.root_rect.height() / input.root_offset_height
    };
    Some(SurfacePlacement {
        left: (left - input.root_rect.left) / scale_x - input.root_client_left
            + input.root_scroll_left,
        top: (top - input.root_rect.top) / scale_y - input.root_client_top + input.root_scroll_top,
        max_width: input.visible.width(),
        max_height: input.visible.height(),
    })
}

/// Platform-neutral owner state. Event adapters call `activate`, `dismiss`, and
/// `reader_interacted`; ownership ids come from the interaction registry.
#[derive(Clone, Debug, Default)]
pub struct TextInteractionState {
    target: Option<TextInteractionTarget>,
    active: Option<ActiveTextInteraction>,
    pointer_selecting: bool,
    keyboard_selecting: bool,
    selection_changed_during_gesture: bool,
}

impl TextInteractionState {
    pub fn binding(&self) -> TextInteractionBinding {
        TextInteractionBinding {
            active: self.active.clone(),
        }
    }

    pub fn target(&self) -> Option<&TextInteractionTarget> {
        self.target.as_ref()
    }

    /// Install the owner returned by the framework gesture dispatch.
    pub fn activate(
        &mut self,
        id: impl Into<String>,
        trigger: TextInteractionTrigger,
        target: TextInteractionTarget,
    ) {
        let id = id.into();
        self.target = Some(target);
        self.active = Some(ActiveTextInteraction { id, trigger });
    }

    /// Dismiss the owner and hide the surface.
    pub fn dismiss(&mut self) {
        self.target = None;
        self.active = None;
    }

    /// Registered-owner or dispatcher replacement always dismisses the old surface.
    pub fn owners_changed(&mut self) {
        self.dismiss();
    }

    pub fn begin_pointer_selection(&mut self, primary_button_inside_root: bool) {
        self.dismiss();
        self.selection_changed_during_gesture = false;
        self.pointer_selecting = primary_button_inside_root;
    }

    pub fn begin_keyboard_selection(&mut self) {
        self.keyboard_selecting = true;
        self.dismiss();
    }

    pub fn note_selection_changed_during_gesture(&mut self) {
        if self.pointer_selecting || self.keyboard_selecting {
            self.selection_changed_during_gesture = true;
        }
    }

    pub fn finish_pointer_selection(&mut self) -> bool {
        if !self.pointer_selecting {
            return false;
        }
        self.pointer_selecting = false;
        true
    }

    pub fn finish_keyboard_selection(&mut self) -> bool {
        if !self.keyboard_selecting {
            return false;
        }
        self.keyboard_selecting = false;
        true
    }

    /// Escape, window blur, or pointer cancellation terminates both gestures.
    pub fn cancel(&mut self) {
        self.pointer_selecting = false;
        self.keyboard_selecting = false;
        self.dismiss();
    }

    pub fn take_selection_changed_during_gesture(&mut self) -> bool {
        std::mem::take(&mut self.selection_changed_during_gesture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_prefers_above_selection_when_visible() {
        let visible = Bounds {
            left: 0.0,
            top: 0.0,
            right: 500.0,
            bottom: 500.0,
        };
        let placement = place_text_interaction(&SurfacePlacementInput {
            visible,
            rects: vec![Bounds {
                left: 100.0,
                top: 100.0,
                right: 200.0,
                bottom: 120.0,
            }],
            source_rect: Bounds::default(),
            source_scroll_left: 0.0,
            source_scroll_top: 0.0,
            point: None,
            surface_width: 50.0,
            surface_height: 30.0,
            root_rect: visible,
            root_offset_width: 500.0,
            root_offset_height: 500.0,
            root_client_left: 0.0,
            root_client_top: 0.0,
            root_scroll_left: 0.0,
            root_scroll_top: 0.0,
        })
        .unwrap();
        assert_eq!(placement.left, 125.0);
        assert_eq!(placement.top, 62.0);
    }

    #[test]
    fn composer_clips_visible_bottom() {
        let root = rect_bounds(0.0, 0.0, 500.0, 500.0);
        let visible = visible_bounds(
            root,
            500.0,
            500.0,
            &[],
            Some(rect_bounds(0.0, 420.0, 500.0, 80.0)),
        );
        assert_eq!(visible.bottom, 420.0);
    }
}

/// Result of one selection-change pass before the adapter calls the framework dispatcher.
#[derive(Clone, Debug, PartialEq)]
pub enum SelectionUpdate {
    Ignore,
    DismissOnly,
    Dispatch {
        selection: TextSelection,
        text: String,
    },
}

/// Compute the oracle's selectionchange transition. The adapter supplies the
/// already validated native selection and its projected text.
pub fn decide_selection_update(
    state: &mut TextInteractionState,
    selection: Option<(TextSelection, String)>,
    surface_contains_focus: bool,
) -> SelectionUpdate {
    if state.pointer_selecting || state.keyboard_selecting {
        state.selection_changed_during_gesture = true;
        return SelectionUpdate::Ignore;
    }
    if state
        .target
        .as_ref()
        .is_some_and(|target| target.point.is_some())
        || surface_contains_focus
    {
        return SelectionUpdate::Ignore;
    }
    state.selection_changed_during_gesture = false;
    state.dismiss();
    match selection {
        Some((selection, text)) if !text.is_empty() => {
            SelectionUpdate::Dispatch { selection, text }
        }
        _ => SelectionUpdate::DismissOnly,
    }
}

/// Hit-test facts for a contextmenu gesture.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMenuFacts {
    pub inside_surface: bool,
    pub inside_root: bool,
    /// Native equivalent of an interactive/editable target or explicit exclusion.
    pub interactive_or_excluded: bool,
    /// Browser keyboard contextmenu detection (`clientX == 0 && clientY == 0`).
    pub keyboard: bool,
    /// Whether the point falls inside the current selection, always true for keyboard invocation.
    pub inside_selection: bool,
    pub selection: Option<(TextSelection, String)>,
    pub point: InteractionPoint,
}

/// Result before framework dispatch.
#[derive(Clone, Debug, PartialEq)]
pub enum ContextMenuDecision {
    Ignore,
    Dispatch {
        selection: Option<(TextSelection, String)>,
        point: InteractionPoint,
    },
}

/// Compute the oracle's contextmenu transition. A non-null result still needs
/// the framework dispatcher to choose an owner; empty dispatch means no surface.
pub fn decide_context_menu(
    state: &mut TextInteractionState,
    facts: ContextMenuFacts,
) -> ContextMenuDecision {
    if facts.inside_surface || !facts.inside_root || facts.interactive_or_excluded {
        return ContextMenuDecision::Ignore;
    }
    state.pointer_selecting = false;
    state.dismiss();
    let selection = if facts.keyboard || facts.inside_selection {
        facts.selection
    } else {
        None
    };
    ContextMenuDecision::Dispatch {
        selection,
        point: facts.point,
    }
}
