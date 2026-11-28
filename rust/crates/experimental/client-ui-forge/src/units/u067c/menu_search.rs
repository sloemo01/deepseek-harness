//! Keyboard behavior of the search field at the top of a menu.

/// Keys that must stay in the search input so they move its caret rather than menu focus.
pub fn keeps_in_field(key: &str) -> bool {
    matches!(key, "Home" | "End" | "ArrowLeft" | "ArrowRight")
}

/// Native key-event decision matching `searchFieldKeyDown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchKeyDecision {
    pub stop_propagation: bool,
    pub prevent_default: bool,
    pub choose_first: bool,
}

pub fn search_field_key_down(key: &str, composing: bool, has_first: bool) -> SearchKeyDecision {
    let stop_propagation = keeps_in_field(key);
    let choose = key == "Enter" && !composing && has_first;
    SearchKeyDecision {
        stop_propagation,
        prevent_default: choose,
        choose_first: choose,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arrows_stay_and_enter_chooses_only_outside_composition() {
        assert!(search_field_key_down("ArrowLeft", false, false).stop_propagation);
        assert!(search_field_key_down("Enter", false, true).choose_first);
        assert!(!search_field_key_down("Enter", true, true).choose_first);
        assert!(!search_field_key_down("Enter", false, false).choose_first);
    }
}
