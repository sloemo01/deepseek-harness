//! Pure request-projection geometry shared by model routes and pricing.

use super::types::ImageDimensions;

pub type ProjectedDimensions = ImageDimensions;

fn positive_f64(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// Compute aspect-preserving integer dimensions within pixel and edge limits.
///
/// Small images are never enlarged. The shrinking axis floors first and the
/// other edge rounds to nearest, then the result walks inward until the exact
/// total-pixel cap is satisfied, matching the TypeScript implementation.
pub fn request_image_dimensions(
    width: u32,
    height: u32,
    max_pixels: u64,
    max_width: Option<u32>,
    max_height: Option<u32>,
) -> ProjectedDimensions {
    assert!(
        width > 0 && height > 0,
        "source dimensions must be positive"
    );
    assert!(max_pixels > 0, "max_pixels must be positive");
    let width_f = f64::from(width);
    let height_f = f64::from(height);
    let mut scale = (max_pixels as f64 / (width_f * height_f)).sqrt().min(1.0);
    if let Some(max_width) = max_width {
        scale = scale.min(f64::from(max_width) / width_f);
    }
    if let Some(max_height) = max_height {
        scale = scale.min(f64::from(max_height) / height_f);
    }
    if scale == 1.0 {
        return ImageDimensions { width, height };
    }

    if width >= height {
        let mut projected_width = ((width_f * scale).floor() as u32).max(1);
        let mut projected_height =
            ((f64::from(projected_width) * height_f / width_f).round() as u32).max(1);
        while u64::from(projected_width) * u64::from(projected_height) > max_pixels
            && projected_width > 1
        {
            projected_width -= 1;
            projected_height =
                ((f64::from(projected_width) * height_f / width_f).round() as u32).max(1);
        }
        ImageDimensions {
            width: projected_width,
            height: projected_height,
        }
    } else {
        let mut projected_height = ((height_f * scale).floor() as u32).max(1);
        let mut projected_width =
            ((f64::from(projected_height) * width_f / height_f).round() as u32).max(1);
        while u64::from(projected_width) * u64::from(projected_height) > max_pixels
            && projected_height > 1
        {
            projected_height -= 1;
            projected_width =
                ((f64::from(projected_height) * width_f / height_f).round() as u32).max(1);
        }
        ImageDimensions {
            width: projected_width,
            height: projected_height,
        }
    }
}

/// Dimensions with an exact long edge; the short edge rounds to nearest.
pub fn long_edge_dimensions(width: u32, height: u32, long_edge: u32) -> ProjectedDimensions {
    assert!(width > 0 && height > 0 && positive_f64(f64::from(long_edge)));
    if long_edge >= width.max(height) {
        return ImageDimensions { width, height };
    }
    if width >= height {
        ImageDimensions {
            width: long_edge,
            height: ((f64::from(long_edge) * f64::from(height) / f64::from(width)).round() as u32)
                .max(1),
        }
    } else {
        ImageDimensions {
            width: ((f64::from(long_edge) * f64::from(width) / f64::from(height)).round() as u32)
                .max(1),
            height: long_edge,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_small_images() {
        assert_eq!(
            request_image_dimensions(10, 20, 1000, None, None),
            ImageDimensions {
                width: 10,
                height: 20
            }
        );
        assert_eq!(
            long_edge_dimensions(10, 20, 30),
            ImageDimensions {
                width: 10,
                height: 20
            }
        );
    }

    #[test]
    fn respects_pixels_and_long_edge() {
        let d = request_image_dimensions(4000, 2000, 1_000_000, None, None);
        assert!(u64::from(d.width) * u64::from(d.height) <= 1_000_000);
        assert_eq!(
            long_edge_dimensions(4000, 2000, 1000),
            ImageDimensions {
                width: 1000,
                height: 500
            }
        );
    }
}
