//! Scrollbar skin geometry and tokens from `scrollbar.css`.

/// `--dsh-scrollbar-width`: the bar's layout width (and height for horizontal
/// bars) in px. A surface aligning itself beside a space-consuming bar reads
/// this instead of hardcoding the number.
pub const SCROLLBAR_WIDTH: f32 = 5.0;

/// `--dsh-scrollbar-thumb-border` default in px.
pub const SCROLLBAR_THUMB_BORDER: f32 = 0.0;

/// `--dsh-scrollbar-track-margin` default in px.
pub const SCROLLBAR_TRACK_MARGIN: f32 = 0.0;

/// The thumb's fully-round radius (`border-radius: 999px; corner-shape: round`).
pub const SCROLLBAR_THUMB_RADIUS: f32 = 999.0;

/// Surface elevation tier selecting the scrollbar thumb token pair: the l1
/// pair is the base-surface default; an elevated surface (menu, popover,
/// dialog) rebinds to the l2 pair on its own container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollbarElevation {
    #[default]
    L1,
    L2,
}

impl ScrollbarElevation {
    /// `--dsh-scrollbar-thumb` binding for this tier (`scrollbar.css`).
    pub fn thumb_token(self) -> &'static str {
        match self {
            Self::L1 => "--dsw-alias-scrollbar-bg-l1",
            Self::L2 => "--dsw-alias-scrollbar-bg-l2",
        }
    }

    /// `--dsh-scrollbar-thumb-hover` binding for this tier.
    pub fn thumb_hover_token(self) -> &'static str {
        match self {
            Self::L1 => "--dsw-alias-scrollbar-hover-l1",
            Self::L2 => "--dsw-alias-scrollbar-hover-l2",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l1_is_the_base_pair() {
        assert_eq!(
            ScrollbarElevation::L1.thumb_token(),
            "--dsw-alias-scrollbar-bg-l1"
        );
        assert_eq!(
            ScrollbarElevation::L1.thumb_hover_token(),
            "--dsw-alias-scrollbar-hover-l1"
        );
    }

    #[test]
    fn l2_is_the_elevated_pair() {
        assert_eq!(
            ScrollbarElevation::L2.thumb_token(),
            "--dsw-alias-scrollbar-bg-l2"
        );
        assert_eq!(
            ScrollbarElevation::L2.thumb_hover_token(),
            "--dsw-alias-scrollbar-hover-l2"
        );
    }
}
