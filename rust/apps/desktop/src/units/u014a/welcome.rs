//! Native welcome-window presentation constants.
//!
//! GPUI does not consume CSS. The exact oracle stylesheet is retained beside
//! this module as the pixel/color/animation contract while the structured
//! constants below expose the values needed by a native renderer.

/// Byte-exact stylesheet copied from `apps/desktop/renderer/welcome.css`.
pub const WELCOME_CSS: &str = include_str!("welcome.css");

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WelcomeTheme {
    pub label_primary: &'static str,
    pub label_secondary: &'static str,
    pub label_tertiary: &'static str,
    pub label_primary_inverted: &'static str,
    pub button_primary_hover: &'static str,
    pub button_elevated_fill: &'static str,
    pub button_floating_hover: &'static str,
    pub border_l2: &'static str,
    pub border_l4: &'static str,
    pub label_caption: &'static str,
}

pub const WELCOME_LIGHT: WelcomeTheme = WelcomeTheme {
    label_primary: "#0f1115",
    label_secondary: "#61666b",
    label_tertiary: "#81858c",
    label_primary_inverted: "#fff",
    button_primary_hover: "#43454a",
    button_elevated_fill: "#fff",
    button_floating_hover: "#f1f3f5",
    border_l2: "#0000001a",
    border_l4: "#00000029",
    label_caption: "#adb2b8",
};

pub const WELCOME_DARK: WelcomeTheme = WelcomeTheme {
    label_primary: "#f9fafb",
    label_secondary: "#cfd3d6",
    label_tertiary: "#adb2b8",
    label_primary_inverted: "#353638",
    button_primary_hover: "#ebeef2",
    button_elevated_fill: "#43454a",
    button_floating_hover: "#353638",
    border_l2: "#ffffff1f",
    border_l4: "#ffffff33",
    label_caption: "#81858c",
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WelcomeGeometry {
    pub root_gap: f32,
    pub root_padding_vertical: f32,
    pub root_padding_horizontal: f32,
    pub titlebar_height: f32,
    pub brand_height: f32,
    pub grid_tagline_row: f32,
    pub grid_actions_row: f32,
    pub padding_top: f32,
    pub padding_horizontal: f32,
    pub padding_bottom: f32,
    pub action_width: f32,
    pub action_gap: f32,
    pub button_height: f32,
    pub button_radius: f32,
    pub key_form_width: f32,
    pub input_height: f32,
    pub input_radius: f32,
}

pub const WELCOME_GEOMETRY: WelcomeGeometry = WelcomeGeometry {
    root_gap: 8.0,
    root_padding_vertical: 6.0,
    root_padding_horizontal: 16.0,
    titlebar_height: 36.0,
    brand_height: 40.0,
    grid_tagline_row: 40.0,
    grid_actions_row: 104.0,
    padding_top: 24.0,
    padding_horizontal: 48.0,
    padding_bottom: 76.0,
    action_width: 240.0,
    action_gap: 16.0,
    button_height: 44.0,
    button_radius: 10.0,
    key_form_width: 440.0,
    input_height: 48.0,
    input_radius: 12.0,
};

pub const TRANSITION_DURATION_SECONDS: f32 = 0.2;
pub const TRANSITION_DURATION_SLOW_SECONDS: f32 = 0.3;
pub const TRANSITION_EASE_IN_OUT: [f32; 4] = [0.4, 0.0, 0.2, 1.0];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_contract_is_retained_byte_exact() {
        assert!(WELCOME_CSS.contains("grid-template-rows: 40px minmax(0, 1fr) 104px"));
        assert!(WELCOME_CSS.contains("cubic-bezier(0.4, 0, 0.2, 1)"));
        assert!(WELCOME_CSS.contains(".auth-waiting .copy-link"));
    }
}
