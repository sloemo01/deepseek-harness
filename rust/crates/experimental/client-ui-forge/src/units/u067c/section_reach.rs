//! Lazy reach of changes-view file sections.
//!
//! The browser oracle uses `IntersectionObserver` with `1200px 0px`. Native GPUI has no DOM
//! observer, so this platform-neutral owner records section bounds and performs exactly the same
//! once-only reach decision against the files scrollport. Render adapters feed it layout bounds.

use std::collections::{HashMap, HashSet};

pub const REACH_MARGIN_PX: f32 = 1200.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalBounds {
    pub top: f32,
    pub bottom: f32,
}

impl VerticalBounds {
    fn intersects_with_margin(&self, viewport: Self) -> bool {
        self.bottom >= viewport.top - REACH_MARGIN_PX
            && self.top <= viewport.bottom + REACH_MARGIN_PX
    }
}

/// Once-only section reach tracker. Without measurement every section is considered reached at
/// once, matching environments without `IntersectionObserver`.
#[derive(Default)]
pub struct SectionReach {
    waiting: HashMap<String, VerticalBounds>,
    reached: HashSet<String>,
    measuring: bool,
}

impl SectionReach {
    pub fn new(measuring: bool) -> Self {
        Self {
            waiting: HashMap::new(),
            reached: HashSet::new(),
            measuring,
        }
    }

    /// Register a section. It is reached immediately when no measurement facility exists.
    pub fn observe(&mut self, id: impl Into<String>, bounds: VerticalBounds) -> bool {
        let id = id.into();
        if self.reached.contains(&id) {
            return true;
        }
        if !self.measuring {
            self.reached.insert(id);
            return true;
        }
        self.waiting.insert(id, bounds);
        false
    }

    pub fn update_bounds(&mut self, id: &str, bounds: VerticalBounds) {
        if let Some(waiting) = self.waiting.get_mut(id) {
            *waiting = bounds;
        }
    }

    /// Mark every waiting section intersecting the viewport reached; reached sections stay mounted.
    pub fn viewport_moved(&mut self, viewport: VerticalBounds) -> Vec<String> {
        let hit: Vec<String> = self
            .waiting
            .iter()
            .filter_map(|(id, bounds)| bounds.intersects_with_margin(viewport).then(|| id.clone()))
            .collect();
        for id in &hit {
            self.waiting.remove(id);
            self.reached.insert(id.clone());
        }
        hit
    }

    pub fn release(&mut self, id: &str) {
        self.waiting.remove(id);
    }

    pub fn is_reached(&self, id: &str) -> bool {
        self.reached.contains(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn margin_reaches_once_and_stays_mounted() {
        let mut reach = SectionReach::new(true);
        assert!(!reach.observe(
            "a",
            VerticalBounds {
                top: 1300.0,
                bottom: 1400.0
            }
        ));
        assert_eq!(
            reach.viewport_moved(VerticalBounds {
                top: 0.0,
                bottom: 99.0
            }),
            Vec::<String>::new()
        );
        assert_eq!(
            reach.viewport_moved(VerticalBounds {
                top: 0.0,
                bottom: 100.0
            }),
            vec!["a"]
        );
        assert!(reach.is_reached("a"));
        assert!(
            reach
                .viewport_moved(VerticalBounds {
                    top: 5000.0,
                    bottom: 5100.0
                })
                .is_empty()
        );
        assert!(reach.is_reached("a"));
    }
}
