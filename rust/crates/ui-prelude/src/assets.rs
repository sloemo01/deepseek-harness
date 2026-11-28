//! Embedded asset source: icon artwork (with theme replacements), brand mark, brand fonts.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use gpui::{App, AssetSource, Result, SharedString};

use crate::icons::{
    FISH_LOGO_ASSET, FISH_LOGO_SVG, ICON_ARTWORK, IconWeight, artwork, icon_asset_path,
};

/// Montserrat faces from `ui-theme/src/styles/brand-font.css` (300/400/500).
pub const BRAND_FONTS: &[(&str, &[u8])] = &[
    (
        "fonts/montserrat-light.woff2",
        include_bytes!("../../../../packages/client/ui-theme/src/styles/montserrat-light.woff2"),
    ),
    (
        "fonts/montserrat-regular.woff2",
        include_bytes!("../../../../packages/client/ui-theme/src/styles/montserrat-regular.woff2"),
    ),
    (
        "fonts/montserrat-medium.woff2",
        include_bytes!("../../../../packages/client/ui-theme/src/styles/montserrat-medium.woff2"),
    ),
];

/// Raster/vector product artwork whose bytes must survive the Rust rewrite exactly.
/// Paths are stable native asset keys; values are the oracle files from the
/// TypeScript client packages.
pub const STATIC_ASSETS: &[(&str, &[u8])] = &[
    (
        "assets/ui-brand-official/breach-atlas.webp",
        include_bytes!(
            "../../../../packages/client/ui-brand-official/src/client/assets/breach-atlas.webp"
        ),
    ),
    (
        "assets/ui-chat/running-whale@2x.png",
        include_bytes!(
            "../../../../packages/client/ui-chat/src/client/assets/running-whale@2x.png"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-back.svg",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-back.svg"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-code.svg",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-code.svg"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-compact.svg",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-compact.svg"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-detailed.svg",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-detailed.svg"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-office.svg",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-office.svg"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-recharge.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-recharge.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-recharge-dark.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-recharge-dark.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-recharge-zh.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-recharge-zh.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-recharge-zh-dark.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-recharge-zh-dark.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-standard.svg",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-standard.svg"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-welcome.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-welcome.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-welcome-dark.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-welcome-dark.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-welcome-zh.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-welcome-zh.webp"
        ),
    ),
    (
        "assets/ui-settings-account/onboarding-welcome-zh-dark.webp",
        include_bytes!(
            "../../../../packages/client/ui-settings-account/src/client/assets/onboarding-welcome-zh-dark.webp"
        ),
    ),
];

/// Theme-plugin icon overrides keyed by symbol id (`IconReplacements`).
pub type IconReplacements = HashMap<String, String>;

/// The application's [`AssetSource`]. Clones share one replacement table, so a
/// theme can swap artwork after the app started (the `theme/change` path of `installIconSprite`).
#[derive(Clone, Default)]
pub struct DshAssets {
    replacements: Arc<RwLock<IconReplacements>>,
}

impl DshAssets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the whole override table; unknown symbol ids are rejected.
    pub fn set_icon_replacements(&self, replacements: IconReplacements) -> Result<()> {
        for id in replacements.keys() {
            let known = ICON_ARTWORK.iter().any(|a| {
                [IconWeight::Regular, IconWeight::Medium]
                    .iter()
                    .any(|w| crate::icons::icon_symbol_id(a.glyph, *w) == *id)
            });
            if !known {
                return Err(anyhow::anyhow!("unknown icon symbol id {id}"));
            }
        }
        *self
            .replacements
            .write()
            .map_err(|_| anyhow::anyhow!("icon replacements poisoned"))? = replacements;
        Ok(())
    }

    fn icon(&self, rest: &str) -> Option<Cow<'static, [u8]>> {
        let (glyph, weight) = rest.rsplit_once('-')?;
        let weight = IconWeight::parse(weight)?;
        let art = artwork(glyph)?;
        let id = crate::icons::icon_symbol_id(glyph, weight);
        if let Some(svg) = self.replacements.read().ok()?.get(&id) {
            return Some(Cow::Owned(svg.clone().into_bytes()));
        }
        Some(Cow::Borrowed(art.svg(weight).as_bytes()))
    }
}

impl AssetSource for DshAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(rest) = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"))
        {
            return Ok(self.icon(rest));
        }
        if path == FISH_LOGO_ASSET {
            return Ok(Some(Cow::Borrowed(FISH_LOGO_SVG.as_bytes())));
        }
        Ok(BRAND_FONTS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes))
            .or_else(|| {
                STATIC_ASSETS
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, bytes)| Cow::Borrowed(*bytes))
            }))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all: Vec<SharedString> = ICON_ARTWORK
            .iter()
            .flat_map(|a| {
                [
                    icon_asset_path(a.glyph, IconWeight::Regular),
                    icon_asset_path(a.glyph, IconWeight::Medium),
                ]
            })
            .collect();
        all.push(FISH_LOGO_ASSET.into());
        all.extend(BRAND_FONTS.iter().map(|(p, _)| SharedString::from(*p)));
        all.extend(STATIC_ASSETS.iter().map(|(p, _)| SharedString::from(*p)));
        Ok(all.into_iter().filter(|p| p.starts_with(path)).collect())
    }
}

/// Register Montserrat with the GPUI text system.
pub fn register_brand_fonts(cx: &mut App) -> Result<()> {
    cx.text_system().add_fonts(
        BRAND_FONTS
            .iter()
            .map(|(_, bytes)| Cow::Borrowed(*bytes))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_icons_and_replacements() {
        let assets = DshAssets::new();
        let regular = assets
            .load("icons/plus-outline-regular.svg")
            .unwrap()
            .unwrap();
        assert!(regular.starts_with(b"<svg"));
        assert!(assets.load("icons/nope-regular.svg").unwrap().is_none());
        assets
            .set_icon_replacements(HashMap::from([(
                "dsw-icon-plus-outline-regular".into(),
                "<svg/>".into(),
            )]))
            .unwrap();
        assert_eq!(
            &*assets
                .load("icons/plus-outline-regular.svg")
                .unwrap()
                .unwrap(),
            b"<svg/>"
        );
        assert!(
            assets
                .set_icon_replacements(HashMap::from([("bogus".into(), String::new())]))
                .is_err()
        );
        assert!(assets.load(FISH_LOGO_ASSET).unwrap().is_some());
        assert_eq!(assets.list("fonts/").unwrap().len(), 3);
        assert_eq!(
            assets.list("assets/ui-settings-account/").unwrap().len(),
            14
        );
        assert!(
            assets
                .load("assets/ui-brand-official/breach-atlas.webp")
                .unwrap()
                .is_some()
        );
    }
}
