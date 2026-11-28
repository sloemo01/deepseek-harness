//! Behavior of review lens controls, segmented keyboard navigation, and viewed progress.

use super::changes_store::ChangesLens;
use crate::units::u044::types::ForgeFileLayer;

pub const LENSES: [ChangesLens; 4] = [
    ChangesLens::All,
    ChangesLens::Layer(ForgeFileLayer::Interface),
    ChangesLens::Layer(ForgeFileLayer::Implementation),
    ChangesLens::Layer(ForgeFileLayer::Test),
];

pub fn lens_label_key(lens: &ChangesLens) -> &'static str {
    match lens {
        ChangesLens::All => "lens.all",
        ChangesLens::Layer(ForgeFileLayer::Interface) => "lens.interface",
        ChangesLens::Layer(ForgeFileLayer::Implementation) => "lens.implementation",
        ChangesLens::Layer(ForgeFileLayer::Test) => "lens.test",
    }
}

/// Arrow/Home/End movement across enabled segments, wrapping in both directions.
pub fn move_segment<T: Copy + PartialEq>(values: &[T], current: T, key: &str) -> Option<T> {
    if values.is_empty() {
        return None;
    }
    let at = values.iter().position(|value| *value == current)?;
    let next = match key {
        "ArrowLeft" | "ArrowUp" => (at + values.len() - 1) % values.len(),
        "ArrowRight" | "ArrowDown" => (at + 1) % values.len(),
        "Home" => 0,
        "End" => values.len() - 1,
        _ => return None,
    };
    Some(values[next])
}

/// A disabled test lens has no count because hidden tests are not counted.
pub fn lens_segment(lens: &ChangesLens, count: usize, hide_tests: bool) -> (usize, bool) {
    let disabled = matches!(lens, ChangesLens::Layer(ForgeFileLayer::Test)) && hide_tests;
    (if disabled { 0 } else { count }, disabled)
}

pub const RING_RADIUS: f32 = 5.5;
pub const RING_BOX: f32 = 14.0;
pub const RING_STROKE: f32 = 2.0;

/// Circumference and dash lengths of the clockwise progress ring beginning at twelve o'clock.
pub fn viewed_ring(viewed: u32, total: u32) -> Option<(f32, f32)> {
    if total == 0 {
        return None;
    }
    let circumference = 2.0 * std::f32::consts::PI * RING_RADIUS;
    Some((
        (viewed as f32 / total as f32) * circumference,
        circumference,
    ))
}

/// Whether count-bearing controls fit, exactly the fractional width comparison of the measured implementation.
pub fn counts_fit(required: f32, available: f32) -> bool {
    available != 0.0 && required <= available
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_segments() {
        assert_eq!(move_segment(&["a", "b"], "a", "ArrowLeft"), Some("b"));
        assert_eq!(move_segment(&["a", "b"], "a", "ArrowRight"), Some("b"));
        assert_eq!(move_segment(&["a", "b"], "b", "End"), Some("b"))
    }
    #[test]
    fn zero_total_has_no_ring() {
        assert_eq!(viewed_ring(0, 0), None)
    }
}
