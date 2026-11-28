//! Fixed-palette artwork: the fish logo constants, sidebar guide artwork, and
//! the per-instance id rewriting of `CodeFileIcon`.
//!
//! GPUI renders multi-color SVG documents through `img()` once the shell's
//! asset source can serve them; [`UiPrimitivesAssets`] is the narrow additive
//! asset source the shell chains beside `DshAssets`.

use std::borrow::Cow;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AssetSource, SharedString};

/// Native viewBox of [`FISH_LOGO_PATH`] (width and height in user units).
pub const FISH_LOGO_VIEWBOX: (f32, f32) = (23.16, 17.04);

/// The fish silhouette path data, exported for consumers that compose their
/// own svg (entrance effects, masks) around the same geometry. Rendered form
/// lives in `dsh_ui_prelude::FishLogo`.
pub const FISH_LOGO_PATH: &str = "M22.9168 1.43018C22.6713 1.31018 22.5658 1.53918 22.4223 1.65519C22.3733 1.69269 22.3318 1.74169 22.2903 1.78669C21.9317 2.1697 21.5127 2.42121 20.9657 2.39121C20.1657 2.34621 19.4827 2.59771 18.8787 3.20973C18.7502 2.45521 18.3236 2.0047 17.6746 1.71569C17.3351 1.56568 16.9916 1.41518 16.7536 1.08867C16.5876 0.856163 16.5421 0.597155 16.4591 0.341647C16.4061 0.187643 16.3536 0.0301382 16.1761 0.00363739C15.9836 -0.0263635 15.9081 0.135141 15.8326 0.270145C15.5306 0.822162 15.4136 1.43018 15.4251 2.0462C15.4516 3.43174 16.0366 4.53527 17.1991 5.3203C17.3311 5.4103 17.3651 5.5003 17.3236 5.63181C17.2441 5.90231 17.1501 6.16482 17.0671 6.43533C17.0141 6.60784 16.9351 6.64584 16.7501 6.57033C16.1121 6.30383 15.5611 5.90931 15.074 5.4328C14.2475 4.63328 13.5 3.75075 12.568 3.05973C12.349 2.89822 12.13 2.74822 11.9034 2.60522C10.9524 1.68169 12.028 0.923165 12.277 0.833162C12.5375 0.739159 12.3675 0.41615 11.5259 0.42015C10.6844 0.42365 9.91439 0.705658 8.93286 1.08117C8.78935 1.13767 8.63835 1.17867 8.48384 1.21267C7.59332 1.04367 6.66829 1.00617 5.70226 1.11517C3.88321 1.31768 2.43016 2.1777 1.36213 3.64575C0.0790928 5.4103 -0.222916 7.41536 0.146595 9.50642C0.535106 11.7105 1.66014 13.535 3.38869 14.9616C5.18125 16.4406 7.24581 17.1657 9.60138 17.0266C11.0319 16.9441 12.6245 16.7526 14.421 15.2321C14.874 15.4576 15.3496 15.5476 16.1381 15.6151C16.7456 15.6716 17.3306 15.5851 17.7836 15.4911C18.4931 15.3411 18.4441 14.6841 18.1876 14.5636C16.1081 13.595 16.5646 13.9891 16.1496 13.67C17.2061 12.42 18.8202 10.1979 19.3182 7.17235C19.3672 6.83834 19.4297 6.36783 19.4222 6.09732C19.4182 5.93231 19.4562 5.86831 19.6447 5.84931C20.1657 5.78931 20.6712 5.64681 21.1357 5.3913C22.4833 4.65528 23.0268 3.44624 23.1548 1.9972C23.1738 1.77569 23.1508 1.54668 22.9168 1.43018ZM11.1749 14.4736C9.15936 12.889 8.18184 12.3675 7.77832 12.39C7.40081 12.4125 7.46881 12.8445 7.55182 13.126C7.63882 13.404 7.75182 13.5955 7.91033 13.8396C8.01983 14.0011 8.09533 14.2411 7.80083 14.4216C7.15181 14.8231 6.02327 14.2866 5.97027 14.2601C4.65673 13.4865 3.5587 12.4655 2.78467 11.069C2.03715 9.72493 1.60314 8.28289 1.53164 6.74384C1.51264 6.37233 1.62214 6.24082 1.99215 6.17332C2.47916 6.08332 2.98118 6.06432 3.46769 6.13582C5.52476 6.43633 7.27581 7.35586 8.74385 8.8129C9.58188 9.64243 10.2159 10.634 10.8689 11.6025C11.5634 12.631 12.3105 13.611 13.262 14.4146C13.598 14.6961 13.866 14.9101 14.1225 15.0681C13.349 15.1546 12.058 15.1731 11.1749 14.4746L11.1749 14.4736ZM12.141 8.25988C12.141 8.09488 12.273 7.96338 12.439 7.96338C12.4765 7.96338 12.5105 7.97088 12.541 7.98188C12.5825 7.99688 12.6205 8.01938 12.6505 8.05338C12.7035 8.10588 12.7335 8.18088 12.7335 8.25988C12.7335 8.42489 12.6015 8.55639 12.4355 8.55639C12.2695 8.55639 12.141 8.42489 12.141 8.25988ZM15.1415 9.79893C14.949 9.87793 14.7565 9.94544 14.5715 9.95294C14.2845 9.96794 13.9715 9.85143 13.8015 9.70893C13.5375 9.48742 13.3485 9.36342 13.2695 8.97691C13.2355 8.8119 13.2545 8.55639 13.2845 8.40989C13.3525 8.09438 13.277 7.89187 13.0545 7.70787C12.8735 7.55786 12.643 7.51636 12.39 7.51636C12.2955 7.51636 12.209 7.47486 12.1445 7.44136C12.039 7.38886 11.9519 7.25735 12.035 7.09585C12.0615 7.04335 12.19 6.91584 12.22 6.89334C12.5635 6.69784 12.9595 6.76184 13.326 6.90834C13.6655 7.04735 13.9225 7.30236 14.292 7.66287C14.6695 8.09838 14.7375 8.21838 14.9525 8.54539C15.1225 8.8009 15.277 9.06341 15.3831 9.36392C15.4471 9.55142 15.3641 9.70493 15.1415 9.79893Z";

/// Complete fixed-palette SVG document of `GuideArtworkBrowser` (viewBox 36×36).
pub const GUIDE_ARTWORK_BROWSER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36" fill="none"><path d="M17.9995 28.1465C23.6034 28.1465 28.1461 23.6038 28.1461 18C28.1461 12.3963 23.6034 7.85352 17.9995 7.85352C12.3958 7.85352 7.85303 12.3963 7.85303 18C7.85303 23.6038 12.3958 28.1465 17.9995 28.1465Z" stroke="#539CFA" stroke-width="2"/><path d="M8.57764 18H27.4211" stroke="#539CFA" stroke-width="2" stroke-linecap="square"/><path d="M17.999 28.1467C20.0576 28.1467 21.6228 23.6039 21.6228 18C21.6228 12.3963 20.0576 7.85352 17.999 7.85352" stroke="#539CFA" stroke-width="2"/><path d="M17.9992 28.1467C15.9407 28.1467 14.3755 23.6039 14.3755 18C14.3755 12.3963 15.9407 7.85352 17.9992 7.85352" stroke="#539CFA" stroke-width="2"/></svg>"##;

/// Complete fixed-palette SVG document of `GuideArtworkFiles` (viewBox 36×36).
pub const GUIDE_ARTWORK_FILES_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36" fill="none"><path d="M10.7603 27.922H24.6817C26.3441 27.922 27.1753 27.922 27.8102 27.5984C28.3687 27.3139 28.8228 26.8598 29.1074 26.3012C29.4309 25.6663 29.4309 24.8351 29.4309 23.1727V15.4936" stroke="#FFCD78" stroke-width="1.97886"/><path d="M13.1597 8.07812C13.4182 8.07818 13.6727 8.14336 13.8989 8.26855L16.7554 9.84961C16.9817 9.97485 17.2369 10.041 17.4956 10.041H26.106C26.9492 10.0412 27.6323 10.7251 27.6323 11.5684V24.5371C27.6323 25.3805 26.9483 26.0645 26.105 26.0645H8.09619C7.25281 26.0645 6.56884 25.3805 6.56885 24.5371V9.60449C6.56909 8.76133 7.25297 8.07812 8.09619 8.07812H13.1597ZM9.81592 14.5508V16.5293H24.3999V14.5508H9.81592Z" fill="#FFBC4D"/></svg>"##;

/// Asset path of the browser guide artwork.
pub const GUIDE_ARTWORK_BROWSER_ASSET: &str = "ui-primitives/guide-artwork-browser.svg";
/// Asset path of the files guide artwork.
pub const GUIDE_ARTWORK_FILES_ASSET: &str = "ui-primitives/guide-artwork-files.svg";

/// Additive asset source serving this package's fixed-palette SVG artwork.
/// Chain it beside `DshAssets` when building the shell asset source; the
/// `img()` element renders these documents at full color.
#[derive(Debug, Default)]
pub struct UiPrimitivesAssets;

impl AssetSource for UiPrimitivesAssets {
    fn load(&self, path: &str) -> dsh_prelude::anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            GUIDE_ARTWORK_BROWSER_ASSET => {
                Some(Cow::Borrowed(GUIDE_ARTWORK_BROWSER_SVG.as_bytes()))
            }
            GUIDE_ARTWORK_FILES_ASSET => Some(Cow::Borrowed(GUIDE_ARTWORK_FILES_SVG.as_bytes())),
            _ => None,
        })
    }

    fn list(&self, path: &str) -> dsh_prelude::anyhow::Result<Vec<SharedString>> {
        Ok([
            SharedString::from(GUIDE_ARTWORK_BROWSER_ASSET),
            SharedString::from(GUIDE_ARTWORK_FILES_ASSET),
        ]
        .into_iter()
        .filter(|p| p.starts_with(path))
        .collect())
    }
}

/// Render fixed-palette artwork for a sidebar guide entry
/// (`GuideArtworkBrowser`): an ornamental image hidden from assistive
/// technology in the browser; the native port exposes no accessibility tree.
pub fn guide_artwork_browser(size: f32) -> gpui::Img {
    gpui::img(GUIDE_ARTWORK_BROWSER_ASSET).size(gpui::px(size))
}

/// Render fixed-palette artwork for a sidebar guide entry (`GuideArtworkFiles`).
pub fn guide_artwork_files(size: f32) -> gpui::Img {
    gpui::img(GUIDE_ARTWORK_FILES_ASSET).size(gpui::px(size))
}

/// `CODE_FILE_ICON_ID_TOKEN` (`code-file-icon-artwork.ts`, owned by unit u131b):
/// the placeholder replaced with one instance id before SVG insertion.
pub const CODE_FILE_ICON_ID_TOKEN: &str = "__DSH_CODE_ICON_INSTANCE__";

/// Rewrite the shared artwork's placeholder ids for one instance
/// (`CodeFileIcon.tsx`): per-instance ids keep gradients and clip paths
/// independent when two glyphs share a document.
///
/// * `artwork` — inner SVG markup for the category, as the table serves it.
/// * `instance_id` — the `dsh-code-icon-<counter>` instance id.
pub fn instantiate_code_file_artwork(artwork: &str, instance_id: &str) -> String {
    artwork.replace(CODE_FILE_ICON_ID_TOKEN, instance_id)
}

/// Compose the complete SVG document a `CodeFileIcon` instance renders: the
/// 20×20 viewBox with the rewritten inner artwork. Render through `img()` via
/// a caller-registered asset or data URI; full-color glyphs cannot use the
/// monochrome `svg()` element.
pub fn code_file_icon_document(artwork: &str, instance_id: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 20\">{}</svg>",
        instantiate_code_file_artwork(artwork, instance_id)
    )
}

/// Instance id allocator mirroring the oracle's `useId` sanitizing: colons are
/// stripped and a module counter keeps two sessions apart.
pub fn code_icon_instance_id(counter: u64) -> String {
    format!("dsh-code-icon-{counter}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artwork_rewrites_every_instance_token() {
        let art = "<linearGradient id=\"__DSH_CODE_ICON_INSTANCE__a\"/><rect fill=\"url(#__DSH_CODE_ICON_INSTANCE__a)\"/>";
        let rewritten = instantiate_code_file_artwork(art, "dsh-code-icon-7");
        assert!(!rewritten.contains(CODE_FILE_ICON_ID_TOKEN));
        assert_eq!(rewritten.matches("dsh-code-icon-7a").count(), 2);
        let document = code_file_icon_document(art, "dsh-code-icon-7");
        assert!(
            document
                .starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 20 20\">")
        );
        assert!(document.ends_with("</svg>"));
    }

    #[test]
    fn guide_artwork_documents_keep_exact_palette() {
        assert!(GUIDE_ARTWORK_BROWSER_SVG.contains("#539CFA"));
        assert!(GUIDE_ARTWORK_FILES_SVG.contains("#FFBC4D"));
        assert!(GUIDE_ARTWORK_FILES_SVG.contains("stroke-width=\"1.97886\""));
        assert!(FISH_LOGO_PATH.starts_with("M22.9168 1.43018"));
    }
}
