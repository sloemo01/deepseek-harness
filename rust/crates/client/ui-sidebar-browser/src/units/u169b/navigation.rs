//! Bounded application-known navigation history.

use super::model::{
    BrowserLoadRequest, BrowserNavigationStatus, BrowserTabState, BrowserTarget,
    current_browser_target,
};

/// Maximum retained application-known navigation entries per tab.
pub const MAX_BROWSER_HISTORY: usize = 100;

/// Owns the application-known URL history and the carrier observation state machine.
///
/// The first load for a request keeps its URL authoritative; another load for
/// the same generation marks the address unknown because the page navigated
/// itself and the carrier cannot always expose where it went.
#[derive(Clone, Debug)]
pub struct BrowserNavigation {
    value: BrowserTabState,
}

impl Default for BrowserNavigation {
    fn default() -> Self {
        Self::new(empty_browser_tab_state())
    }
}

impl BrowserNavigation {
    pub fn new(initial: BrowserTabState) -> Self {
        Self { value: initial }
    }

    pub fn snapshot(&self) -> &BrowserTabState {
        &self.value
    }

    pub fn can_go_back(&self) -> bool {
        can_go_back(&self.value)
    }

    pub fn can_go_forward(&self) -> bool {
        can_go_forward(&self.value)
    }

    /// Add a controlled target and discard its stale forward branch.
    pub fn navigate(&mut self, target: BrowserTarget) -> BrowserLoadRequest {
        let mut entries =
            self.value.entries[..usize::try_from(self.value.index + 1).unwrap_or(0)].to_vec();
        entries.push(target.clone());
        if entries.len() > MAX_BROWSER_HISTORY {
            entries.drain(..entries.len() - MAX_BROWSER_HISTORY);
        }
        let index = entries.len() as isize - 1;
        self.request(
            target,
            BrowserTabState {
                entries,
                index,
                ..self.value.clone()
            },
        )
    }

    /// Select the preceding application-known target.
    pub fn back(&mut self) -> Option<BrowserLoadRequest> {
        if !self.can_go_back() {
            return None;
        }
        let index = self.value.index - 1;
        let target = self.value.entries.get(index as usize)?.clone();
        Some(self.request(
            target,
            BrowserTabState {
                index,
                ..self.value.clone()
            },
        ))
    }

    /// Select the following application-known target.
    pub fn forward(&mut self) -> Option<BrowserLoadRequest> {
        if !self.can_go_forward() {
            return None;
        }
        let index = self.value.index + 1;
        let target = self.value.entries.get(index as usize)?.clone();
        Some(self.request(
            target,
            BrowserTabState {
                index,
                ..self.value.clone()
            },
        ))
    }

    /// Start another load of the selected target without adding an entry.
    pub fn reload(&mut self) -> Option<BrowserLoadRequest> {
        let target = current_browser_target(Some(&self.value))?.clone();
        Some(self.request(target, self.value.clone()))
    }

    /// Record a frame load for its captured revision.
    pub fn frame_loaded(&mut self, revision: u64) {
        match self.value.navigation {
            BrowserNavigationStatus::Loading { revision: current } if current == revision => {
                self.value.navigation = BrowserNavigationStatus::Known { revision };
            }
            BrowserNavigationStatus::Known { revision: current } if current == revision => {
                self.value.navigation = BrowserNavigationStatus::Unknown { revision };
            }
            _ => {}
        }
    }

    fn request(&mut self, target: BrowserTarget, basis: BrowserTabState) -> BrowserLoadRequest {
        let revision = self
            .value
            .request
            .as_ref()
            .map_or(0, |request| request.revision)
            + 1;
        let request = BrowserLoadRequest { revision, target };
        self.value = BrowserTabState {
            request: Some(request.clone()),
            navigation: BrowserNavigationStatus::Loading { revision },
            failure: None,
            ..basis
        };
        request
    }
}

impl Default for BrowserTabState {
    fn default() -> Self {
        empty_browser_tab_state()
    }
}

pub fn empty_browser_tab_state() -> BrowserTabState {
    BrowserTabState {
        entries: Vec::new(),
        index: -1,
        request: None,
        navigation: BrowserNavigationStatus::Empty,
        failure: None,
    }
}

pub fn can_go_back(state: &BrowserTabState) -> bool {
    !matches!(state.navigation, BrowserNavigationStatus::Unknown { .. }) && state.index > 0
}

pub fn can_go_forward(state: &BrowserTabState) -> bool {
    !matches!(state.navigation, BrowserNavigationStatus::Unknown { .. })
        && state.index >= 0
        && (state.index as usize) + 1 < state.entries.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u169b::model::BrowserTargetKind;

    fn target(url: &str) -> BrowserTarget {
        BrowserTarget {
            kind: BrowserTargetKind::Https,
            url: url.into(),
            title: url.into(),
        }
    }

    #[test]
    fn bounds_history_and_tracks_unknown_navigation() {
        let mut navigation = BrowserNavigation::default();
        for index in 0..105 {
            let request = navigation.navigate(target(&format!("https://e/{index}")));
            navigation.frame_loaded(request.revision);
        }
        assert_eq!(navigation.snapshot().entries.len(), MAX_BROWSER_HISTORY);
        assert_eq!(navigation.snapshot().index, 99);
        assert!(navigation.can_go_back());
        assert!(!navigation.can_go_forward());
        let first = navigation.back().unwrap();
        navigation.frame_loaded(first.revision);
        assert!(navigation.can_go_forward());
        let revision = navigation.reload().unwrap().revision;
        navigation.frame_loaded(revision);
        navigation.frame_loaded(revision);
        assert!(matches!(
            navigation.snapshot().navigation,
            BrowserNavigationStatus::Unknown { .. }
        ));
        assert!(!navigation.can_go_back());
    }
}
