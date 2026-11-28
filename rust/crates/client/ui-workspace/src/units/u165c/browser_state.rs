//! Platform-neutral interaction state machine of the workspace browser chrome,
//! ported from the `WorkspaceBrowser` component body in
//! `rows/WorkspaceBrowser.tsx`. The GPUI view drives these transitions and
//! performs the focus/scroll side effects they prescribe.

use crate::units::u163a::model::SessionId;
use crate::units::u165c::search::sanitize_search_query;

/// Query/expansion/reveal state that outlives the tree and the input, so
/// collapsing the sidebar does not silently drop an in-progress filter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BrowserChrome {
    query: String,
    search_expanded: bool,
    /// Search gestures animate spacing; entering wide layout from the rail
    /// lands at its final geometry.
    spacing_motion: bool,
    /// Rail search = expand + land in the search box: the flag arms before the
    /// expand request; once the shell flips wide the input mounts and takes focus.
    search_on_expand: bool,
    last_search_request: u64,
    reveal_session_id: Option<SessionId>,
}

/// Side effects the host shell must perform after a committed transition.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ChromeEffects {
    /// Focus the search input (with preventScroll).
    pub focus_search: bool,
    /// Ask the shell to expand the sidebar.
    pub expand_sidebar: bool,
    /// Close the add-workspace flow.
    pub close_add_workspace: bool,
    /// Blur the search input.
    pub blur_search: bool,
}

impl BrowserChrome {
    pub fn query(&self) -> &str {
        &self.query
    }
    pub fn search_expanded(&self) -> bool {
        self.search_expanded
    }
    pub fn spacing_motion(&self) -> bool {
        self.spacing_motion
    }
    pub fn search_on_expand(&self) -> bool {
        self.search_on_expand
    }
    pub fn reveal_session_id(&self) -> Option<&SessionId> {
        self.reveal_session_id.as_ref()
    }

    /// Controlled input commit: sanitize into the wire contract.
    pub fn set_query(&mut self, value: &str) {
        self.query = sanitize_search_query(value);
        if !self.normalized_query().is_empty() {
            self.reveal_session_id = None;
        }
    }

    /// Sanitized, trimmed query driving search behavior.
    pub fn normalized_query(&self) -> String {
        crate::units::u165c::search::normalized_query(&self.query)
    }

    /// `changeSearchExpanded`: gestures animate spacing only in wide layout.
    pub fn change_search_expanded(&mut self, expanded: bool, wide: bool) {
        self.spacing_motion = wide;
        self.search_expanded = expanded;
    }

    /// Escape inside the input or the clear button: empty the query and collapse.
    pub fn dismiss_search(&mut self, wide: bool) {
        self.query.clear();
        self.change_search_expanded(false, wide);
    }

    /// Clicking the collapsed search pill: close the add flow, expand, focus.
    pub fn activate_search(&mut self, wide: bool) -> ChromeEffects {
        self.change_search_expanded(true, wide);
        ChromeEffects {
            focus_search: true,
            close_add_workspace: true,
            ..ChromeEffects::default()
        }
    }

    /// Render-time commit of a shell search-request counter plus the effect
    /// half of the shortcut. `input_inert` mirrors the input-mounted-inside-an
    /// inert-subtree check the web component performs. Repeated counters are
    /// ignored. The wide-layout spacing-motion reset runs on every commit,
    /// exactly like the during-render state write.
    pub fn commit_search_request(
        &mut self,
        search_request: u64,
        wide: bool,
        input_inert: bool,
    ) -> ChromeEffects {
        let is_new = self.last_search_request != search_request;
        if is_new {
            self.last_search_request = search_request;
            if search_request != 0 {
                self.search_expanded = true;
                self.spacing_motion = wide;
                if !wide {
                    self.search_on_expand = true;
                }
            }
        }
        if !wide && self.spacing_motion {
            self.spacing_motion = false;
        }
        if !is_new || search_request == 0 {
            return ChromeEffects::default();
        }
        let mut effects = ChromeEffects {
            close_add_workspace: true,
            ..ChromeEffects::default()
        };
        if !wide || input_inert {
            self.search_on_expand = true;
            effects.expand_sidebar = true;
        } else {
            effects.focus_search = true;
        }
        effects
    }

    /// The shell flipped wide while the rail gesture was in flight: after the
    /// column slide the input takes focus and the flag clears. The view owns
    /// the timer; this is the firing transition.
    pub fn complete_search_on_expand(&mut self) -> ChromeEffects {
        if !self.search_on_expand {
            return ChromeEffects::default();
        }
        self.search_on_expand = false;
        ChromeEffects {
            focus_search: true,
            ..ChromeEffects::default()
        }
    }

    /// Outside-click dismissal: never while the rail gesture is in flight, and
    /// a non-empty query keeps the expansion. Returns whether to collapse.
    pub fn outside_click(&mut self, wide: bool) -> ChromeEffects {
        let mut effects = ChromeEffects {
            blur_search: true,
            ..ChromeEffects::default()
        };
        if !wide || !self.search_expanded || self.search_on_expand {
            return ChromeEffects::default();
        }
        if self.normalized_query().is_empty() {
            self.change_search_expanded(false, wide);
        }
        effects.focus_search = false;
        effects
    }

    /// Opening a search result: reveal the row in the tree, clear the search,
    /// collapse. The caller performs the navigation itself.
    pub fn open_search_result(&mut self, session_id: &SessionId, wide: bool) {
        self.reveal_session_id = Some(session_id.clone());
        self.query.clear();
        self.change_search_expanded(false, wide);
    }

    /// The chosen Session row has been revealed; acknowledge exactly that one.
    pub fn acknowledge_reveal(&mut self, session_id: &SessionId) {
        if self.reveal_session_id.as_ref() == Some(session_id) {
            self.reveal_session_id = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_clears_reveal_when_non_empty() {
        let mut chrome = BrowserChrome::default();
        chrome.open_search_result(&"s1".to_owned(), true);
        assert_eq!(chrome.reveal_session_id(), Some(&"s1".to_owned()));
        chrome.set_query("abc");
        assert_eq!(chrome.reveal_session_id(), None);
    }

    #[test]
    fn dismiss_search_clears_and_collapses() {
        let mut chrome = BrowserChrome::default();
        chrome.set_query("abc");
        chrome.change_search_expanded(true, true);
        chrome.dismiss_search(true);
        assert_eq!(chrome.query(), "");
        assert!(!chrome.search_expanded());
    }

    #[test]
    fn search_request_arms_rail_path() {
        let mut chrome = BrowserChrome::default();
        let effects = chrome.commit_search_request(1, false, false);
        assert!(chrome.search_expanded());
        assert!(!chrome.spacing_motion());
        assert!(chrome.search_on_expand());
        assert!(effects.expand_sidebar);
        assert!(effects.close_add_workspace);
    }

    #[test]
    fn search_request_focuses_when_wide() {
        let mut chrome = BrowserChrome::default();
        let effects = chrome.commit_search_request(1, true, false);
        assert!(effects.focus_search);
        assert!(!effects.expand_sidebar);
        assert!(chrome.spacing_motion());
    }

    #[test]
    fn repeated_counter_is_ignored_for_state_but_effects_follow_source() {
        let mut chrome = BrowserChrome::default();
        chrome.commit_search_request(1, true, false);
        let spacing = chrome.spacing_motion();
        // Committing the same counter again must not re-arm state changes.
        chrome.commit_search_request(1, true, false);
        assert_eq!(chrome.spacing_motion(), spacing);
    }

    #[test]
    fn complete_on_expand_focuses_once() {
        let mut chrome = BrowserChrome::default();
        chrome.commit_search_request(1, false, false);
        let effects = chrome.complete_search_on_expand();
        assert!(effects.focus_search);
        assert!(!chrome.search_on_expand());
        let effects = chrome.complete_search_on_expand();
        assert!(!effects.focus_search);
    }

    #[test]
    fn outside_click_keeps_non_empty_query_expanded() {
        let mut chrome = BrowserChrome::default();
        chrome.change_search_expanded(true, true);
        chrome.set_query("abc");
        chrome.outside_click(true);
        assert!(chrome.search_expanded());
        chrome.dismiss_search(true);
        chrome.change_search_expanded(true, true);
        chrome.outside_click(true);
        assert!(!chrome.search_expanded());
    }

    #[test]
    fn outside_click_inert_during_rail_gesture() {
        let mut chrome = BrowserChrome::default();
        chrome.commit_search_request(1, false, false);
        let effects = chrome.outside_click(true);
        assert!(!effects.blur_search);
        assert!(chrome.search_expanded());
    }

    #[test]
    fn acknowledge_only_matching_reveal() {
        let mut chrome = BrowserChrome::default();
        chrome.open_search_result(&"s1".to_owned(), true);
        chrome.acknowledge_reveal(&"s2".to_owned());
        assert_eq!(chrome.reveal_session_id(), Some(&"s1".to_owned()));
        chrome.acknowledge_reveal(&"s1".to_owned());
        assert_eq!(chrome.reveal_session_id(), None);
    }
}
