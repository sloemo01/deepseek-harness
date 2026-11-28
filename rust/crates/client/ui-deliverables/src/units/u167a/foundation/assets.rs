//! Embedded SVG asset source for the deliverables unit.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use gpui::{App, AssetSource, Result, SharedString};

use super::icons::{FISH_LOGO_ASSET, FISH_LOGO_SVG, ICON_ARTWORK, IconWeight, icon_asset_path};

pub type IconReplacements = HashMap<String, String>;

/// Asset source for generated product glyphs. The integration composes it with
/// the application-wide source; this unit deliberately does not embed unrelated
/// brand assets owned by other migration lanes.
#[derive(Clone, Default)]
pub struct DshAssets {
    replacements: Arc<RwLock<IconReplacements>>,
}

impl DshAssets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_icon_replacements(&self, replacements: IconReplacements) -> Result<()> {
        for id in replacements.keys() {
            let known = ICON_ARTWORK.iter().any(|a| {
                [IconWeight::Regular, IconWeight::Medium]
                    .iter()
                    .any(|w| super::icons::icon_symbol_id(a.glyph, *w) == *id)
            });
            if !known {
                return Err(dsh_prelude::anyhow::anyhow!("unknown icon symbol id {id}"));
            }
        }
        *self.replacements.write().expect("icon replacements lock") = replacements;
        Ok(())
    }
}

impl AssetSource for DshAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == FISH_LOGO_ASSET {
            return Ok(Some(Cow::Borrowed(FISH_LOGO_SVG.as_bytes())));
        }
        for art in ICON_ARTWORK {
            for weight in [IconWeight::Regular, IconWeight::Medium] {
                if icon_asset_path(art.glyph, weight) == path {
                    let id = super::icons::icon_symbol_id(art.glyph, weight);
                    if let Some(replacement) = self
                        .replacements
                        .read()
                        .expect("icon replacements lock")
                        .get(&id)
                    {
                        return Ok(Some(Cow::Owned(replacement.clone().into_bytes())));
                    }
                    return Ok(Some(Cow::Borrowed(art.svg(weight).as_bytes())));
                }
            }
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = Vec::new();
        if path.is_empty() || path == "icons" {
            for art in ICON_ARTWORK {
                for weight in [IconWeight::Regular, IconWeight::Medium] {
                    out.push(icon_asset_path(art.glyph, weight));
                }
            }
        }
        Ok(out)
    }
}

pub fn register_brand_fonts(_cx: &mut App) -> Result<()> {
    Ok(())
}
