//! Font ladder logic from `gradient-shadow-text.css`.
//!
//! The markdown ladder scales with the integer content font size
//! (`--dsh-content-font-size`, 10–22px, default 14) through its pixel delta;
//! code typography follows the separate code size setting
//! (`--dsh-code-font-size`, 10–16px, default 11). The fixed UI scale
//! (`xl-24` … `xxxs-11`) does not scale.

/// One resolved typeface entry: weight, style, px size and px line height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontSpec {
    pub weight: u32,
    pub italic: bool,
    pub size: f32,
    pub line_height: f32,
}

const fn spec(weight: u32, italic: bool, size: f32, line_height: f32) -> FontSpec {
    FontSpec {
        weight,
        italic,
        size,
        line_height,
    }
}

/// `--dsh-content-font-size` bounds (written as an integer px value).
pub const CONTENT_FONT_SIZE_MIN: i32 = 10;
pub const CONTENT_FONT_SIZE_MAX: i32 = 22;
pub const CONTENT_FONT_SIZE_DEFAULT: i32 = 14;

/// `--dsh-code-font-size` bounds.
pub const CODE_FONT_SIZE_MIN: i32 = 10;
pub const CODE_FONT_SIZE_MAX: i32 = 16;
pub const CODE_FONT_SIZE_DEFAULT: i32 = 11;

/// `--dsh-content-font-size-secondary`:
/// `min(size − 1, max(13, size − 2))` — `max(13px, …)` selects the delta, not
/// a font-size floor.
pub fn secondary_content_size(size: i32) -> i32 {
    (size - 1).min(13.max(size - 2))
}

/// Resolved markdown and UI typography for one pair of settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontLadder {
    pub content_size: i32,
    pub code_size: i32,
}

impl Default for FontLadder {
    fn default() -> Self {
        Self {
            content_size: CONTENT_FONT_SIZE_DEFAULT,
            code_size: CODE_FONT_SIZE_DEFAULT,
        }
    }
}

impl FontLadder {
    pub fn new(content_size: i32, code_size: i32) -> Self {
        Self {
            content_size,
            code_size,
        }
    }

    /// `--dsh-content-font-delta`: size − 14.
    fn delta(&self) -> f32 {
        (self.content_size - CONTENT_FONT_SIZE_DEFAULT) as f32
    }

    /// `--dsh-content-font-delta-secondary`: secondary − 13.
    fn delta_secondary(&self) -> f32 {
        (secondary_content_size(self.content_size) - 13) as f32
    }

    /// `--dsh-code-font-delta`: code size − 11.
    fn code_delta(&self) -> f32 {
        (self.code_size - CODE_FONT_SIZE_DEFAULT) as f32
    }

    pub fn markdown_h1(&self) -> FontSpec {
        spec(700, false, 21.0 + self.delta(), 30.0 + self.delta())
    }
    pub fn markdown_h2(&self) -> FontSpec {
        spec(700, false, 19.0 + self.delta(), 28.0 + self.delta())
    }
    pub fn markdown_h3(&self) -> FontSpec {
        spec(700, false, 18.0 + self.delta(), 26.0 + self.delta())
    }
    pub fn markdown_h4(&self) -> FontSpec {
        spec(600, false, self.content_size as f32, 24.0 + self.delta())
    }
    pub fn markdown_base(&self) -> FontSpec {
        spec(400, false, self.content_size as f32, 24.0 + self.delta())
    }
    pub fn markdown_base_strong(&self) -> FontSpec {
        spec(600, false, self.content_size as f32, 24.0 + self.delta())
    }
    pub fn markdown_base_italic(&self) -> FontSpec {
        spec(400, true, self.content_size as f32, 24.0 + self.delta())
    }
    pub fn markdown_base_strong_italic(&self) -> FontSpec {
        spec(600, true, self.content_size as f32, 24.0 + self.delta())
    }
    pub fn markdown_table(&self) -> FontSpec {
        spec(
            400,
            false,
            self.secondary() as f32,
            22.0 + self.delta_secondary(),
        )
    }
    pub fn markdown_table_head(&self) -> FontSpec {
        spec(
            500,
            false,
            self.secondary() as f32,
            22.0 + self.delta_secondary(),
        )
    }
    /// `--dsh-content-font-size-secondary` for this content size.
    pub fn secondary(&self) -> i32 {
        secondary_content_size(self.content_size)
    }
    pub fn markdown_small(&self) -> FontSpec {
        spec(400, false, 12.0, 20.0)
    }
    pub fn markdown_small_strong(&self) -> FontSpec {
        spec(600, false, 12.0, 20.0)
    }
    pub fn markdown_small_italic(&self) -> FontSpec {
        spec(400, true, 12.0, 20.0)
    }
    pub fn markdown_small_strong_italic(&self) -> FontSpec {
        spec(600, true, 12.0, 20.0)
    }
    /// Inline code: `calc(12px + code-delta) / calc(19px + code-delta)`.
    pub fn markdown_code(&self) -> FontSpec {
        spec(
            400,
            false,
            12.0 + self.code_delta(),
            19.0 + self.code_delta(),
        )
    }
    /// Code blocks use the code size setting itself.
    pub fn markdown_code_block(&self) -> FontSpec {
        spec(400, false, self.code_size as f32, 19.0 + self.code_delta())
    }
    /// Small code variant inside tool row expansion cards.
    pub fn markdown_code_block_small(&self) -> FontSpec {
        spec(400, false, self.code_size as f32, 16.0 + self.code_delta())
    }

    // Fixed UI scale (`--dsw-font-*`): does not follow the settings.
    pub fn xl_24(&self) -> FontSpec {
        spec(600, false, 24.0, 32.0)
    }
    pub fn l_20(&self) -> FontSpec {
        spec(500, false, 20.0, 28.0)
    }
    pub fn m_18(&self) -> FontSpec {
        spec(500, false, 16.0, 28.0)
    }
    pub fn base_16(&self) -> FontSpec {
        spec(400, false, 16.0, 24.0)
    }
    pub fn base_strong_16(&self) -> FontSpec {
        spec(500, false, 16.0, 24.0)
    }
    pub fn s_14(&self) -> FontSpec {
        spec(400, false, 14.0, 22.0)
    }
    pub fn s_strong_14(&self) -> FontSpec {
        spec(500, false, 14.0, 22.0)
    }
    pub fn xs_13(&self) -> FontSpec {
        spec(400, false, 13.0, 20.0)
    }
    pub fn xs_strong_13(&self) -> FontSpec {
        spec(500, false, 13.0, 20.0)
    }
    pub fn xxs_12(&self) -> FontSpec {
        spec(400, false, 12.0, 18.0)
    }
    pub fn xxs_strong_12(&self) -> FontSpec {
        spec(500, false, 12.0, 18.0)
    }
    pub fn xxxs_11(&self) -> FontSpec {
        spec(400, false, 11.0, 14.0)
    }
    pub fn xxxs_strong_11(&self) -> FontSpec {
        spec(500, false, 11.0, 14.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_size_matches_the_sheet_examples() {
        // Commented examples in gradient-shadow-text.css: 10→9, 14→13, 15→13, 22→20.
        assert_eq!(secondary_content_size(10), 9);
        assert_eq!(secondary_content_size(14), 13);
        assert_eq!(secondary_content_size(15), 13);
        assert_eq!(secondary_content_size(22), 20);
    }

    #[test]
    fn default_ladder_matches_figma_base_values() {
        let ladder = FontLadder::default();
        assert_eq!(ladder.markdown_h1(), spec(700, false, 21.0, 30.0));
        assert_eq!(ladder.markdown_h2(), spec(700, false, 19.0, 28.0));
        assert_eq!(ladder.markdown_h3(), spec(700, false, 18.0, 26.0));
        assert_eq!(ladder.markdown_h4(), spec(600, false, 14.0, 24.0));
        assert_eq!(ladder.markdown_base(), spec(400, false, 14.0, 24.0));
        assert_eq!(ladder.markdown_table(), spec(400, false, 13.0, 22.0));
        assert_eq!(ladder.markdown_code(), spec(400, false, 12.0, 19.0));
        assert_eq!(ladder.markdown_code_block(), spec(400, false, 11.0, 19.0));
        assert_eq!(
            ladder.markdown_code_block_small(),
            spec(400, false, 11.0, 16.0)
        );
    }

    #[test]
    fn headings_and_body_share_the_content_delta() {
        let ladder = FontLadder::new(18, 13);
        assert_eq!(ladder.markdown_h1().size, 25.0);
        assert_eq!(ladder.markdown_h1().line_height, 34.0);
        assert_eq!(ladder.markdown_base().size, 18.0);
        assert_eq!(ladder.markdown_base().line_height, 28.0);
    }

    #[test]
    fn code_typography_follows_the_code_delta() {
        let ladder = FontLadder::new(14, 16);
        assert_eq!(ladder.markdown_code().size, 17.0);
        assert_eq!(ladder.markdown_code_block().size, 16.0);
        assert_eq!(ladder.markdown_code_block().line_height, 24.0);
        assert_eq!(ladder.markdown_code_block_small().line_height, 21.0);
    }

    #[test]
    fn table_tracks_the_secondary_delta() {
        let ladder = FontLadder::new(22, 11);
        // secondary 20 → delta_secondary 7 → line height 22+7.
        assert_eq!(ladder.markdown_table().size, 20.0);
        assert_eq!(ladder.markdown_table().line_height, 29.0);
        // but at 15 the secondary clamps to 13 with delta 0.
        let ladder = FontLadder::new(15, 11);
        assert_eq!(ladder.markdown_table().line_height, 22.0);
    }

    #[test]
    fn fixed_scale_does_not_scale() {
        let ladder = FontLadder::new(22, 16);
        assert_eq!(ladder.s_14(), spec(400, false, 14.0, 22.0));
        assert_eq!(ladder.markdown_small(), spec(400, false, 12.0, 20.0));
    }
}
