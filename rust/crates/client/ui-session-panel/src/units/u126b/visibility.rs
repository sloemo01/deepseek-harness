//! Session panel visibility (`visibility.ts`).
//!
//! The panel docks when the window has room and the user pinned it
//! (persisted under `dsh.sessionPanel.pinned`); without room it opens as an
//! overlay for one session and closes itself once that session gains room.

use std::collections::HashMap;

pub const PINNED_STORAGE_KEY: &str = "dsh.sessionPanel.pinned";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Docked,
    Overlay,
    Hidden,
}

/// Presentation for a session given whether its dock probe fits.
pub fn presentation_of(
    fits: bool,
    pinned: bool,
    overlay: Option<&str>,
    session_id: &str,
) -> Presentation {
    if fits {
        return if pinned {
            Presentation::Docked
        } else {
            Presentation::Hidden
        };
    }
    if overlay == Some(session_id) {
        Presentation::Overlay
    } else {
        Presentation::Hidden
    }
}

#[derive(Clone, Debug)]
pub struct SessionPanelState {
    pub pinned: bool,
    pub overlay: Option<String>,
    /// Session → probe name → measured fit (`None` while detached).
    probes: HashMap<String, HashMap<String, bool>>,
}

impl Default for SessionPanelState {
    fn default() -> Self {
        Self {
            pinned: true,
            overlay: None,
            probes: HashMap::new(),
        }
    }
}

impl SessionPanelState {
    /// Restore from the persisted pinned value (anything but `false` pins).
    pub fn restore(stored: Option<bool>) -> Self {
        Self {
            pinned: stored != Some(false),
            ..Default::default()
        }
    }

    /// Whether `session` can dock: every attached probe reports width ≥ 1px.
    pub fn dockable(&self, session: &str) -> Option<bool> {
        let probes = self.probes.get(session)?;
        (!probes.is_empty()).then(|| probes.values().all(|f| *f))
    }

    /// Record a probe width measurement; `None` detaches the probe.
    pub fn report(&mut self, session: &str, probe: &str, width: Option<f32>) {
        let entry = self.probes.entry(session.to_string()).or_default();
        match width {
            Some(w) => {
                entry.insert(probe.to_string(), w >= 1.0);
            }
            None => {
                entry.remove(probe);
                if entry.is_empty() {
                    self.probes.remove(session);
                }
            }
        }
        if let Some(overlay) = self.overlay.clone() {
            if self.dockable(&overlay) != Some(false) {
                self.overlay = None;
            }
        }
    }

    /// Toggle button: flips pin when dockable, otherwise opens/closes the overlay.
    /// Returns the new pinned value to persist when it changed.
    pub fn toggle(&mut self, session: &str) -> Option<bool> {
        match self.dockable(session)? {
            true => {
                self.pinned = !self.pinned;
                self.overlay = None;
                Some(self.pinned)
            }
            false => {
                self.overlay = if self.overlay.as_deref() == Some(session) {
                    None
                } else {
                    Some(session.to_string())
                };
                None
            }
        }
    }

    pub fn close_overlay(&mut self, session: &str) {
        if self.overlay.as_deref() == Some(session) {
            self.overlay = None;
        }
    }

    pub fn presentation(&self, session: &str) -> Presentation {
        presentation_of(
            self.dockable(session).unwrap_or(false),
            self.pinned,
            self.overlay.as_deref(),
            session,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docks_or_overlays_by_room() {
        let mut s = SessionPanelState::restore(None);
        assert_eq!(s.toggle("a"), None);
        s.report("a", "dock", Some(320.0));
        assert_eq!(s.presentation("a"), Presentation::Docked);
        assert_eq!(s.toggle("a"), Some(false));
        s.report("a", "dock", Some(0.0));
        s.toggle("a");
        assert_eq!(s.presentation("a"), Presentation::Overlay);
        s.report("a", "dock", Some(400.0));
        assert_eq!(s.overlay, None);
    }
}
