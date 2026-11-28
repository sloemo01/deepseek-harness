//! Change-request label fitting and colors.

use crate::units::u044::types::ChangeRequestLabel;

/// Width the `+N` chip reserves before the chip itself is measured.
pub const CHIP_RESERVE: f32 = 36.0;

/// Count the labels that fit before the overflow chip.
pub fn fitting_labels(widths: &[f32], available: f32, chip: f32) -> usize {
    let mut used = 0.0;
    for width in widths {
        used += width;
    }
    if used <= available {
        return widths.len();
    }
    let mut shown = 0;
    used = 0.0;
    for width in widths {
        if used + width + chip > available {
            break;
        }
        used += width;
        shown += 1;
    }
    shown
}

/// Native label colors as the host sets them, with readable text over light and dark fills.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelStyle {
    pub background: String,
    pub foreground: String,
    pub border_transparent: bool,
}

pub fn label_style(color: Option<&str>) -> Option<LabelStyle> {
    let color = color?;
    if color.len() != 6 || !color.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(color, 16).ok()?;
    let red = (value >> 16) as f32;
    let green = ((value >> 8) & 0xff) as f32;
    let blue = (value & 0xff) as f32;
    let luminance = (0.299 * red + 0.587 * green + 0.114 * blue) / 255.0;
    Some(LabelStyle {
        background: format!("#{color}"),
        foreground: if luminance > 0.6 {
            "#1f2328"
        } else {
            "#ffffff"
        }
        .to_string(),
        border_transparent: true,
    })
}

/// Compute the shown/hidden fold of a line after native measurement.
pub fn label_fold(
    labels: &[ChangeRequestLabel],
    widths: &[f32],
    available: f32,
    chip_width: Option<f32>,
    gap: f32,
) -> (usize, usize) {
    let chip = chip_width.unwrap_or(CHIP_RESERVE) + gap;
    let shown = fitting_labels(widths, available, chip);
    (shown, labels.len().saturating_sub(shown))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fitting_all_or_before_chip() {
        assert_eq!(fitting_labels(&[10.0, 10.0], 20.0, 5.0), 2);
        assert_eq!(fitting_labels(&[10.0, 10.0, 10.0], 25.0, 5.0), 2);
    }
    #[test]
    fn label_color_luminance() {
        assert_eq!(label_style(Some("ffffff")).unwrap().foreground, "#1f2328");
        assert_eq!(label_style(Some("000000")).unwrap().foreground, "#ffffff");
        assert!(label_style(Some("zzzzzz")).is_none());
    }
}
