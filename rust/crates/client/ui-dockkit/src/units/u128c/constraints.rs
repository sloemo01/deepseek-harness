//! Interaction limits and dock geometry. The model itself is unbounded; these
//! are the V1 rules the interaction layer enforces before it dispatches, kept
//! pure so they can be asserted without a browser.

use super::tree::dock_pane_ids;
use crate::units::u128b::types::{DockZone, LayoutState, SplitAxis, SplitDirection};

/// V1 caps the docked grid at four panes; floating panes do not count.
pub const MAX_DOCK_PANES: usize = 4;

/// Smallest fraction a divider drag may leave a pane, as a share of its split.
pub const MIN_PANE_FRACTION: f64 = 0.12;

/// Size a tab takes when it first floats, in pixels.
pub const FLOAT_DEFAULT_SIZE: (f64, f64) = (380.0, 300.0);

/// Smallest size a floating panel may be resized to, in pixels.
pub const FLOAT_MIN_SIZE: (f64, f64) = (220.0, 140.0);

/// Fraction of a pane's width or height that counts as its dock edge.
pub const DOCK_EDGE_FRACTION: f64 = 0.25;

/// Number of docked panes; floating panes do not count.
pub fn dock_pane_count(state: &LayoutState) -> usize {
    dock_pane_ids(state).len()
}

/// Whether the docked tree is under `MAX_DOCK_PANES`.
pub fn can_split(state: &LayoutState) -> bool {
    dock_pane_count(state) < MAX_DOCK_PANES
}

/// The five dock regions a tab can be dropped on.
pub const DOCK_ZONES: [DockZone; 5] = [
    DockZone::Center,
    DockZone::Top,
    DockZone::Right,
    DockZone::Bottom,
    DockZone::Left,
];

/// Which dock region a pointer sits in: the closest edge when the pointer is
/// inside its band, else `Center`.
pub fn zone_at(x: f64, y: f64, edge: Option<f64>) -> DockZone {
    let edge = edge.unwrap_or(DOCK_EDGE_FRACTION);
    let mut zone = DockZone::Left;
    let mut distance = x;
    if 1.0 - x < distance {
        zone = DockZone::Right;
        distance = 1.0 - x;
    }
    if y < distance {
        zone = DockZone::Top;
        distance = y;
    }
    if 1.0 - y < distance {
        zone = DockZone::Bottom;
        distance = 1.0 - y;
    }
    if distance < edge {
        zone
    } else {
        DockZone::Center
    }
}

/// How a dock region splits the pane it targets, or `None` for `Center`, which
/// moves the tab into the pane instead.
pub fn zone_split(zone: DockZone) -> Option<(SplitAxis, SplitDirection)> {
    match zone {
        DockZone::Center => None,
        DockZone::Left => Some((SplitAxis::Row, SplitDirection::Before)),
        DockZone::Right => Some((SplitAxis::Row, SplitDirection::After)),
        DockZone::Top => Some((SplitAxis::Column, SplitDirection::Before)),
        DockZone::Bottom => Some((SplitAxis::Column, SplitDirection::After)),
    }
}

/// Clamp divider sizes so no pane falls under `MIN_PANE_FRACTION`; the result
/// sums to 1 with every entry at or above the minimum.
pub fn clamp_sizes(sizes: &[f64], minimum: Option<f64>) -> Vec<f64> {
    let minimum = minimum.unwrap_or(MIN_PANE_FRACTION);
    if sizes.is_empty() {
        return Vec::new();
    }
    let floor = minimum.min(1.0 / sizes.len() as f64);
    let positive: Vec<f64> = sizes
        .iter()
        .map(|size| if *size > 0.0 { *size } else { 0.0 })
        .collect();
    let total: f64 = positive.iter().sum();
    let mut shares: Vec<f64> = if total > 0.0 {
        positive.iter().map(|size| size / total).collect()
    } else {
        positive.iter().map(|_| 1.0 / sizes.len() as f64).collect()
    };
    // Pin every share under the floor at the floor and hand the remainder to
    // the others in proportion; a share that only now drops under joins the
    // pinned set on the next pass, so the result holds the floor exactly.
    let mut pinned: std::collections::HashSet<usize> = std::collections::HashSet::new();
    loop {
        let under: Vec<usize> = shares
            .iter()
            .enumerate()
            .filter(|(index, share)| !pinned.contains(index) && **share < floor)
            .map(|(index, _)| index)
            .collect();
        if under.is_empty() {
            return shares;
        }
        for index in under {
            pinned.insert(index);
        }
        let remainder = 1.0 - pinned.len() as f64 * floor;
        let free_total: f64 = shares
            .iter()
            .enumerate()
            .filter(|(index, _)| !pinned.contains(index))
            .map(|(_, share)| share)
            .sum();
        shares = shares
            .iter()
            .enumerate()
            .map(|(index, share)| {
                if pinned.contains(&index) {
                    floor
                } else {
                    (share / free_total) * remainder
                }
            })
            .collect();
    }
}
