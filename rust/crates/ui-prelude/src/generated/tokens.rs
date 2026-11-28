//! GPUI projection of the canonical platform-neutral design-token values.

use dsh_client_ui_core::theme::ColorRgba;
use dsh_client_ui_core::theme::palette::{self, Palette as NeutralPalette};
use gpui::Rgba;

const fn rgba(color: ColorRgba) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
}

macro_rules! define_gpui_palette {
    ($(($name:literal, $field:ident)),* $(,)?) => {
        /// GPUI-colored projection of every design-platform token.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Palette {
            $(pub $field: Rgba,)*
        }

        impl Palette {
            /// Project the canonical neutral palette into GPUI colors.
            pub const fn from_neutral(palette: NeutralPalette) -> Self {
                Self {
                    $($field: rgba(palette.$field),)*
                }
            }

            /// Look a token up by its CSS custom-property name (with or without `--`).
            pub fn token(&self, name: &str) -> Option<Rgba> {
                match name.trim_start_matches("--") {
                    $($name => Some(self.$field),)*
                    _ => None,
                }
            }
        }
    };
}

dsh_client_ui_core::dsh_palette_tokens!(define_gpui_palette);

pub const LIGHT: Palette = Palette::from_neutral(palette::LIGHT);
pub const DARK: Palette = Palette::from_neutral(palette::DARK);
pub const DARWIN_LIGHT: Palette = Palette::from_neutral(palette::DARWIN_LIGHT);
pub const DARWIN_DARK: Palette = Palette::from_neutral(palette::DARWIN_DARK);
