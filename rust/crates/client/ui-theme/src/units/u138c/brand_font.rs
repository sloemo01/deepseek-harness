//! Montserrat brand font faces from `brand-font.css` (SIL Open Font License,
//! see `Montserrat-OFL.txt` in the oracle package).

/// One `@font-face` entry: weight and its woff2 asset, `font-display: swap`,
/// normal style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrandFontFace {
    pub weight: u32,
    pub asset: &'static str,
}

/// The three Montserrat faces in declared order.
pub const BRAND_FONT_FACES: &[BrandFontFace] = &[
    BrandFontFace {
        weight: 400,
        asset: "montserrat-regular.woff2",
    },
    BrandFontFace {
        weight: 300,
        asset: "montserrat-light.woff2",
    },
    BrandFontFace {
        weight: 500,
        asset: "montserrat-medium.woff2",
    },
];
