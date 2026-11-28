//! Assets private to the native shell update dialog.

use std::borrow::Cow;

use dsh_ui_prelude::DshAssets;
use dsh_ui_prelude::gpui::{AssetSource, Result, SharedString};

/// Stable native key for `apps/desktop/renderer/update-close.svg`.
pub const UPDATE_CLOSE_ASSET: &str = "apps/desktop/update-close.svg";

/// Byte-for-byte oracle artwork. CSS used it as a mask, so its black fill is
/// only coverage; GPUI paints the monochrome coverage in the control's current color.
pub const UPDATE_CLOSE_SVG: &str = r##"<svg preserveAspectRatio="none" overflow="visible" style="display: block;" width="14" height="14" viewBox="0 0 14 14" fill="none" xmlns="http://www.w3.org/2000/svg">
<g id="ic_ds_close_outline_16">
<g id="Vector">
<path d="M12.3522 11.5473L11.5473 12.3522L1.64785 2.45266L2.45267 1.64784L12.3522 11.5473Z" fill="#0F1115"/>
<path d="M11.5473 1.64785L12.3522 2.45267L2.45267 12.3522L1.64785 11.5473L11.5473 1.64785Z" fill="#0F1115"/>
</g>
</g>
</svg>"##;

/// Asset source facade for the shell composition root. It delegates every
/// existing product asset to [`DshAssets`] and adds only this unit's private
/// close glyph, avoiding mutation of the shared icon registry.
#[derive(Clone, Default)]
pub struct UpdateDialogAssets {
    base: DshAssets,
}

impl UpdateDialogAssets {
    pub fn new() -> Self {
        Self {
            base: DshAssets::new(),
        }
    }

    /// Access the wrapped source when a theme owner needs to install icon replacements.
    pub fn base(&self) -> &DshAssets {
        &self.base
    }
}

impl AssetSource for UpdateDialogAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == UPDATE_CLOSE_ASSET {
            return Ok(Some(Cow::Borrowed(UPDATE_CLOSE_SVG.as_bytes())));
        }
        self.base.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = self.base.list(path)?;
        if UPDATE_CLOSE_ASSET.starts_with(path) {
            assets.push(UPDATE_CLOSE_ASSET.into());
        }
        Ok(assets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_exact_close_artwork_and_delegates_product_assets() {
        let assets = UpdateDialogAssets::new();
        assert_eq!(
            assets.load(UPDATE_CLOSE_ASSET).unwrap().unwrap().as_ref(),
            UPDATE_CLOSE_SVG.as_bytes()
        );
        assert!(
            assets
                .load("icons/plus-outline-regular.svg")
                .unwrap()
                .is_some()
        );
        assert!(
            assets
                .list("apps/desktop/")
                .unwrap()
                .contains(&UPDATE_CLOSE_ASSET.into())
        );
    }
}
