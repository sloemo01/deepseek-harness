//! Desktop font-size keyboard shortcuts ported from `installFontSizeShortcuts`
//! in the oracle's `client/index.ts`. Fixed bindings drive both reservation
//! and matching; the increase accepts an optional Shift because the plus
//! glyph lives on Shift+Equal on most layouts.

/// One normalized binding: exact modifier state per key. `primary` has been
/// resolved into the platform modifier (`meta` on macOS, `control`
/// elsewhere), as `shortcuts.describeBinding` does before matching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Binding {
    pub code: &'static str,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

const fn binding(code: &'static str, primary_is_meta: bool, shift: bool) -> Binding {
    Binding {
        code,
        control: !primary_is_meta,
        alt: false,
        shift,
        meta: primary_is_meta,
    }
}

/// The fixed binding sets for both directions, resolved for one platform.
/// Increase: primary+Equal and primary+shift+Equal; decrease: primary+Minus.
pub fn fixed_bindings(primary_is_meta: bool) -> [(Binding, i32); 3] {
    [
        (binding("Equal", primary_is_meta, false), 1),
        (binding("Equal", primary_is_meta, true), 1),
        (binding("Minus", primary_is_meta, false), -1),
    ]
}

/// Command ids registered with the shortcut service.
pub const INCREASE_COMMAND: &str = "fontSize.increase";
pub const DECREASE_COMMAND: &str = "fontSize.decrease";
/// Shortcut group both commands file under.
pub const SHORTCUT_GROUP: &str = "application";

/// One observed keyboard gesture, already normalized by the shortcut runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gesture {
    pub code: &'static str,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    /// IME composition in progress.
    pub composing: bool,
    /// An earlier consumer handled the key.
    pub default_prevented: bool,
    /// Held-key repeat.
    pub repeat: bool,
    /// Focus region of the gesture (`terminal` suppresses the chords).
    pub region_terminal: bool,
}

/// The font size delta one gesture commands, if any. The oracle compares
/// every modifier bit exactly, so a gesture with extra modifiers never
/// matches; composing, default-prevented, repeated and terminal-region
/// gestures drop out before matching.
pub fn match_font_size_gesture(gesture: &Gesture, primary_is_meta: bool) -> Option<i32> {
    if gesture.composing || gesture.default_prevented || gesture.repeat || gesture.region_terminal {
        return None;
    }
    fixed_bindings(primary_is_meta)
        .into_iter()
        .find(|(binding, _)| {
            binding.code == gesture.code
                && binding.control == gesture.control
                && binding.alt == gesture.alt
                && binding.shift == gesture.shift
                && binding.meta == gesture.meta
        })
        .map(|(_, delta)| delta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gesture(code: &'static str, meta: bool, shift: bool) -> Gesture {
        Gesture {
            code,
            meta,
            shift,
            ..Gesture::default()
        }
    }

    #[test]
    fn primary_equal_increases_on_both_platforms() {
        assert_eq!(
            match_font_size_gesture(&gesture("Equal", true, false), true),
            Some(1)
        );
        let ctrl = Gesture {
            code: "Equal",
            control: true,
            ..Gesture::default()
        };
        assert_eq!(match_font_size_gesture(&ctrl, false), Some(1));
    }

    #[test]
    fn primary_shift_equal_increases() {
        assert_eq!(
            match_font_size_gesture(&gesture("Equal", true, true), true),
            Some(1)
        );
    }

    #[test]
    fn primary_minus_decreases_but_shift_minus_does_not() {
        assert_eq!(
            match_font_size_gesture(&gesture("Minus", true, false), true),
            Some(-1)
        );
        assert_eq!(
            match_font_size_gesture(&gesture("Minus", true, true), true),
            None
        );
    }

    #[test]
    fn modifier_bits_compare_exactly() {
        // control+meta together never equals either single primary modifier.
        let both = Gesture {
            code: "Equal",
            control: true,
            meta: true,
            ..Gesture::default()
        };
        assert_eq!(match_font_size_gesture(&both, true), None);
        assert_eq!(match_font_size_gesture(&both, false), None);
        let mut alt = gesture("Equal", true, false);
        alt.alt = true;
        assert_eq!(match_font_size_gesture(&alt, true), None);
    }

    #[test]
    fn composing_prevented_repeat_and_terminal_drop_out() {
        for flag in 0..4 {
            let mut g = gesture("Equal", true, false);
            match flag {
                0 => g.composing = true,
                1 => g.default_prevented = true,
                2 => g.repeat = true,
                _ => g.region_terminal = true,
            }
            assert_eq!(match_font_size_gesture(&g, true), None);
        }
    }

    #[test]
    fn binding_sets_match_the_oracle() {
        let bindings = fixed_bindings(true);
        assert_eq!(bindings.len(), 3);
        assert!(bindings.iter().filter(|(_, delta)| *delta == 1).count() == 2);
        assert!(bindings.iter().filter(|(_, delta)| *delta == -1).count() == 1);
    }
}
