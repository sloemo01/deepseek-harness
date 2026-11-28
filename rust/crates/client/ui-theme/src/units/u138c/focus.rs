//! Focus ring geometry from `focus.css`.

/// `--dsw-focus-ring-width`: the standard ring width in px. Dense tables and
/// toolbars may keep a 1px ring.
pub const FOCUS_RING_WIDTH: f32 = 2.0;

/// Dense-ring width used where components opt out of the standard geometry.
pub const FOCUS_RING_WIDTH_DENSE: f32 = 1.0;

/// `--dsw-focus-ring-color` fallback chain: the ring color defaults to
/// `--dsw-alias-state-business-primary`; under pointer input modality
/// (`html[data-input-modality='pointer']`) non-editable controls paint no
/// ring at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputModality {
    Keyboard,
    Pointer,
}

/// Whether a focus ring is painted for a control, mirroring the
/// `:focus-visible:not(:read-write)` suppression rule. Editable controls keep
/// their focus feedback on click; other controls reveal rings only on
/// keyboard navigation.
pub fn ring_visible(modality: InputModality, editable: bool) -> bool {
    !(modality == InputModality::Pointer && !editable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_always_shows_the_ring() {
        assert!(ring_visible(InputModality::Keyboard, false));
        assert!(ring_visible(InputModality::Keyboard, true));
    }

    #[test]
    fn pointer_hides_the_ring_except_on_editables() {
        assert!(!ring_visible(InputModality::Pointer, false));
        assert!(ring_visible(InputModality::Pointer, true));
    }
}
