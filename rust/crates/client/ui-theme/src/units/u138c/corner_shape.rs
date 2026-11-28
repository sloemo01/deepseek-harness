//! Smooth corner curvature from `corner-shape.css`.

/// `--dsw-corner-shape`: every rounded surface curves along superellipse(1.5) —
/// between a circular arc (superellipse(1)) and a squircle (superellipse(2)).
/// Engines without corner-shape keep circular corners; in the native port the
/// exponent is always available to the rasterizer.
pub const CORNER_SHAPE_EXPONENT: f32 = 1.5;

/// Full-round shapes (50%, 100%, or pill radii far above the box size) opt out:
/// a superellipse deforms a circle into a squircle and squares off capsule
/// ends, so they pair `corner-shape: round` with their border-radius.
pub fn corner_exponent(border_radius: f32, box_extent: f32) -> f32 {
    if box_extent > 0.0 && border_radius * 2.0 >= box_extent {
        1.0
    } else {
        CORNER_SHAPE_EXPONENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_radii_use_the_superellipse() {
        assert_eq!(corner_exponent(8.0, 100.0), CORNER_SHAPE_EXPONENT);
    }

    #[test]
    fn full_round_shapes_stay_circular() {
        assert_eq!(corner_exponent(50.0, 100.0), 1.0);
        assert_eq!(corner_exponent(999.0, 20.0), 1.0);
    }
}
