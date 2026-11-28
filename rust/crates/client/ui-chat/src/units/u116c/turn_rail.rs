//! Compatibility re-exports for the canonical `u115a` turn-rail owner.
//!
//! The implementation moved with Chat view ownership; the migration-unit path
//! remains so existing consumers do not change during consolidation.

pub use crate::units::u115a::turn_navigator::{
    TurnRailAnchor, TurnRailItem, merge_turn_rail_items,
};
