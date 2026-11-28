//! Colour tokens, appearance resolution, elevation and typography from `ui-theme`.

use gpui::{
    App, BoxShadow, FontWeight, Global, Hsla, Rgba, SharedString, WindowAppearance, point, px,
};

use super::generated::tokens;
pub use super::generated::tokens::{Palette, TOKEN_NAMES};

/// Resolved light/dark appearance (`body` vs `body[data-ds-dark-theme]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    pub fn from_window(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
        }
    }

    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }
}

/// The user's theme setting: follow the OS or pin one appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn resolve(self, system: Appearance) -> Appearance {
        match self {
            Self::System => system,
            Self::Light => Appearance::Light,
            Self::Dark => Appearance::Dark,
        }
    }

    /// Settings cycle order: follow system → light → dark.
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }
}

/// Host platform, mirroring `html[data-platform]` plus the Windows titlebar mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// macOS draws the sidebar over window vibrancy instead of an opaque fill.
    pub fn has_vibrancy(self) -> bool {
        self == Self::MacOs
    }

    /// Windows hides the system titlebar and draws a 40px custom one.
    pub fn has_custom_titlebar(self) -> bool {
        self == Self::Windows
    }
}

/// Surface elevation tier selecting the scrollbar thumb pair (`scrollbar.css`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Elevation {
    L1,
    L2,
}

/// Global theme state: resolved palette plus typography.
#[derive(Clone, Debug)]
pub struct Theme {
    pub preference: ThemePreference,
    pub system: Appearance,
    pub appearance: Appearance,
    pub platform: Platform,
    pub palette: Palette,
    pub typography: Typography,
}

impl Global for Theme {}

impl Theme {
    pub fn new(preference: ThemePreference, system: Appearance, platform: Platform) -> Self {
        let appearance = preference.resolve(system);
        Self {
            preference,
            system,
            appearance,
            platform,
            palette: Self::palette_for(appearance, platform),
            typography: Typography::for_platform(platform),
        }
    }

    pub fn palette_for(appearance: Appearance, platform: Platform) -> Palette {
        match (platform.has_vibrancy(), appearance) {
            (true, Appearance::Light) => tokens::DARWIN_LIGHT,
            (true, Appearance::Dark) => tokens::DARWIN_DARK,
            (false, Appearance::Light) => tokens::LIGHT,
            (false, Appearance::Dark) => tokens::DARK,
        }
    }

    pub fn init(cx: &mut App, system: Appearance) {
        let mut theme = Self::new(ThemePreference::System, system, Platform::current());
        theme.typography.resolve_installed(cx);
        cx.set_global(theme);
    }

    pub fn set_system_appearance(&mut self, system: Appearance) {
        self.system = system;
        self.refresh();
    }

    pub fn set_preference(&mut self, preference: ThemePreference) {
        self.preference = preference;
        self.refresh();
    }

    fn refresh(&mut self) {
        self.appearance = self.preference.resolve(self.system);
        self.palette = Self::palette_for(self.appearance, self.platform);
    }

    /// `--dsw-focus-ring-color` default.
    pub fn focus_ring_color(&self) -> Rgba {
        self.palette.alias_state_business_primary
    }

    /// `--dsh-scrollbar-thumb` / `--dsh-scrollbar-thumb-hover` for a surface tier.
    pub fn scrollbar_thumb(&self, elevation: Elevation, hovered: bool) -> Rgba {
        let p = &self.palette;
        match (elevation, hovered) {
            (Elevation::L1, false) => p.alias_scrollbar_bg_l1,
            (Elevation::L1, true) => p.alias_scrollbar_hover_l1,
            (Elevation::L2, false) => p.alias_scrollbar_bg_l2,
            (Elevation::L2, true) => p.alias_scrollbar_hover_l2,
        }
    }

    /// `--dsw-elevation-soft` over the given `--dsw-elevation-stroke-color`.
    pub fn elevation_soft(&self, stroke: Rgba) -> Vec<BoxShadow> {
        vec![
            elevation_stroke(stroke),
            drop(4.0, 16.0, 0.03),
            drop(0.0, 24.0, 0.03),
        ]
    }

    /// `--dsw-elevation-panel`.
    pub fn elevation_panel(&self, stroke: Rgba) -> Vec<BoxShadow> {
        vec![
            elevation_stroke(stroke),
            drop(3.0, 8.0, 0.03),
            drop(0.0, 16.0, 0.02),
        ]
    }

    /// `--dsw-elevation-prominent`.
    pub fn elevation_prominent(&self, stroke: Rgba) -> Vec<BoxShadow> {
        vec![
            elevation_stroke(stroke),
            drop(3.0, 8.0, 0.04),
            drop(0.0, 20.0, 0.05),
        ]
    }

    /// Outward 2px `:focus-visible` outline drawn as a spread shadow (no layout cost).
    pub fn focus_ring(&self) -> BoxShadow {
        BoxShadow {
            color: self.focus_ring_color().into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(super::metrics::focus::RING_WIDTH),
        }
    }

    /// Window clear colour: transparent over macOS vibrancy, the base layer elsewhere.
    pub fn window_background(&self) -> Hsla {
        if self.platform.has_vibrancy() {
            gpui::transparent_black()
        } else {
            self.palette.alias_bg_base.into()
        }
    }
}

/// `--dsw-elevation-stroke`: `0 0 0 0.5px <color>`.
pub fn elevation_stroke(color: Rgba) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(0.5),
    }
}

fn drop(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: alpha,
        }
        .into(),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
    }
}

/// Read the global theme from any GPUI context.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

/// One `font-size` / `line-height` / `font-weight` triple in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextToken {
    pub size: f32,
    pub line_height: f32,
    pub weight: FontWeight,
}

impl TextToken {
    pub const fn new(size: f32, line_height: f32, weight: f32) -> Self {
        Self {
            size,
            line_height,
            weight: FontWeight(weight),
        }
    }
}

/// `--dsh-font-family-text-default` with the web-only system aliases mapped to GPUI's.
pub const TEXT_FAMILY_STACK: &[&str] = &[
    ".SystemUIFont",
    "Segoe UI",
    "PingFang SC",
    "Hiragino Sans GB",
    "Microsoft YaHei",
    "Helvetica Neue",
    "Helvetica",
    "Arial",
];
/// `--dsw-font-family-brand` head; the rest of the stack is [`TEXT_FAMILY_STACK`].
pub const BRAND_FAMILY: &str = "Montserrat";
/// `--dsh-font-family-code-default`.
pub const CODE_FAMILY_STACK: &[&str] = &[
    "SF Mono",
    "JetBrains Mono",
    "Fira Code",
    "Consolas",
    "Liberation Mono",
    "Menlo",
    "Courier",
    "PingFang SC",
    "Microsoft YaHei",
];

/// Content typography (`gradient-shadow-text.css`): every size derives from the
/// integer content size setting (10–22px, default 14px) and the code size (10–16px, default 11px).
#[derive(Clone, Debug)]
pub struct Typography {
    pub text_family: SharedString,
    pub brand_family: SharedString,
    pub code_family: SharedString,
    pub content_font_size: f32,
    pub code_font_size: f32,
}

impl Typography {
    pub fn for_platform(platform: Platform) -> Self {
        let text = match platform {
            Platform::MacOs => ".SystemUIFont",
            Platform::Windows => "Segoe UI",
            Platform::Linux => "Helvetica",
        };
        let code = match platform {
            Platform::MacOs => "SF Mono",
            Platform::Windows => "Consolas",
            Platform::Linux => "Liberation Mono",
        };
        Self {
            text_family: text.into(),
            brand_family: BRAND_FAMILY.into(),
            code_family: code.into(),
            content_font_size: 14.0,
            code_font_size: 11.0,
        }
    }

    /// Pick the first installed family of each CSS stack, like the browser's font matching.
    pub fn resolve_installed(&mut self, cx: &App) {
        let installed = cx.text_system().all_font_names();
        let pick = |stack: &[&str], current: &SharedString| -> SharedString {
            stack
                .iter()
                .find(|name| name.starts_with('.') || installed.iter().any(|f| f == *name))
                .map(|name| SharedString::from(name.to_string()))
                .unwrap_or_else(|| current.clone())
        };
        if !cfg!(target_os = "macos") {
            self.text_family = pick(&TEXT_FAMILY_STACK[1..], &self.text_family);
        }
        self.code_family = pick(CODE_FAMILY_STACK, &self.code_family);
        if !installed.iter().any(|f| f == BRAND_FAMILY) {
            self.brand_family = self.text_family.clone();
        }
    }

    pub fn set_content_font_size(&mut self, size: f32) {
        self.content_font_size = size.round().clamp(10.0, 22.0);
    }

    /// `--dsh-content-font-delta`.
    pub fn delta(&self) -> f32 {
        self.content_font_size - 14.0
    }

    /// `--dsh-content-font-size-secondary`: size − 1 through 14px, then size − 2.
    pub fn secondary_size(&self) -> f32 {
        (self.content_font_size - 1.0).min((self.content_font_size - 2.0).max(13.0))
    }

    fn secondary_delta(&self) -> f32 {
        self.secondary_size() - 13.0
    }

    pub fn markdown_h1(&self) -> TextToken {
        TextToken::new(21.0 + self.delta(), 30.0 + self.delta(), 700.0)
    }
    pub fn markdown_h2(&self) -> TextToken {
        TextToken::new(19.0 + self.delta(), 28.0 + self.delta(), 700.0)
    }
    pub fn markdown_h3(&self) -> TextToken {
        TextToken::new(18.0 + self.delta(), 26.0 + self.delta(), 700.0)
    }
    pub fn markdown_h4(&self) -> TextToken {
        TextToken::new(self.content_font_size, 24.0 + self.delta(), 600.0)
    }
    pub fn markdown_base(&self) -> TextToken {
        TextToken::new(self.content_font_size, 24.0 + self.delta(), 400.0)
    }
    pub fn markdown_strong(&self) -> TextToken {
        TextToken::new(self.content_font_size, 24.0 + self.delta(), 600.0)
    }
    pub fn markdown_table(&self) -> TextToken {
        TextToken::new(self.secondary_size(), 22.0 + self.secondary_delta(), 400.0)
    }
    pub fn markdown_table_head(&self) -> TextToken {
        TextToken::new(self.secondary_size(), 22.0 + self.secondary_delta(), 500.0)
    }
    pub fn markdown_small(&self) -> TextToken {
        TextToken::new(12.0, 20.0, 400.0)
    }
    /// Composer draft (`InputBar.module.css` `.card`).
    pub fn composer(&self) -> TextToken {
        TextToken::new(self.content_font_size, 24.0 + self.delta(), 400.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_size_follows_css_ladder() {
        let mut t = Typography::for_platform(Platform::Linux);
        for (size, secondary) in [(10.0, 9.0), (14.0, 13.0), (15.0, 13.0), (22.0, 20.0)] {
            t.set_content_font_size(size);
            assert_eq!(t.secondary_size(), secondary);
        }
    }

    #[test]
    fn darwin_palettes_expose_glass_tokens() {
        assert!(tokens::DARWIN_LIGHT.specific_sidebar_glass_fill.a > 0.0);
        assert_eq!(
            tokens::LIGHT.token("--dsw-alias-bg-base"),
            Some(tokens::LIGHT.alias_bg_base)
        );
        assert_ne!(tokens::LIGHT.alias_bg_base, tokens::DARK.alias_bg_base);
    }
}
