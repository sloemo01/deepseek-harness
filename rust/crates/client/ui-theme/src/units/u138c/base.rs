//! Base stylesheet constants from `base.css`: font stacks, radii and motion.

/// `--dsh-font-family-text-default`: platform text stack, in fallback order.
pub const FONT_FAMILY_TEXT_DEFAULT: &[&str] = &[
    "-apple-system",
    "BlinkMacSystemFont",
    "Segoe UI",
    "PingFang SC",
    "Hiragino Sans GB",
    "Microsoft YaHei",
    "Helvetica Neue",
    "Helvetica",
    "Arial",
    "sans-serif",
];

/// `--dsh-font-family-code-default`: code stack. Deliberately omits a bare
/// `monospace` tail — Windows CJK falls back to SimSun otherwise.
pub const FONT_FAMILY_CODE_DEFAULT: &[&str] = &[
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

/// `--dsw-font-family-brand`: Montserrat over the default text stack.
pub const BRAND_FONT_FAMILY: &str = "Montserrat";

/// `--ds-ease-in-out` motion curve control points.
pub const EASE_IN_OUT: (f32, f32, f32, f32) = (0.4, 0.0, 0.2, 1.0);
/// `--ds-transition-duration` in seconds.
pub const TRANSITION_DURATION: f32 = 0.2;
/// `--ds-transition-duration-fast` in seconds.
pub const TRANSITION_DURATION_FAST: f32 = 0.1;
/// `--ds-transition-duration-slow` in seconds.
pub const TRANSITION_DURATION_SLOW: f32 = 0.3;

/// `--dsw-radius-xs` in px.
pub const RADIUS_XS: f32 = 4.0;
/// `--dsw-radius-sm` in px.
pub const RADIUS_SM: f32 = 8.0;
/// `--dsw-radius-md` in px.
pub const RADIUS_MD: f32 = 12.0;
/// `--dsw-radius-lg` in px.
pub const RADIUS_LG: f32 = 16.0;
/// `--dsw-radius-xl` in px.
pub const RADIUS_XL: f32 = 20.0;
/// `--dsw-radius-panel` in px.
pub const RADIUS_PANEL: f32 = 28.0;

/// `--dsw-alias-settings-card-fill` rebind: `var(--dsw-alias-bg-layer-2)`.
pub const SETTINGS_CARD_FILL_ALIAS: &str = "--dsw-alias-bg-layer-2";
/// `--dsw-alias-settings-card-stroke` rebind: `var(--dsw-alias-border-l4)`.
pub const SETTINGS_CARD_STROKE_ALIAS: &str = "--dsw-alias-border-l4";

/// Compose the effective user-facing family list the way `base.css` does on
/// `body`: the user's comma-separated list (when set) leads the built-in
/// stack; the repeated families are inert when the list is empty.
pub fn compose_font_stack(user_list: &str, builtin: &[&str]) -> Vec<String> {
    let mut stack: Vec<String> = user_list
        .split(',')
        .map(str::trim)
        .filter(|family| !family.is_empty())
        .map(str::to_owned)
        .collect();
    stack.extend(builtin.iter().map(|family| (*family).to_owned()));
    stack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_user_list_yields_builtin_stack() {
        assert_eq!(
            compose_font_stack("", &["A", "B"]),
            vec!["A".to_owned(), "B".to_owned()]
        );
    }

    #[test]
    fn user_list_leads_the_builtin_stack() {
        assert_eq!(
            compose_font_stack("User Font,Fallback", &["A"]),
            vec![
                "User Font".to_owned(),
                "Fallback".to_owned(),
                "A".to_owned()
            ]
        );
    }

    #[test]
    fn whitespace_only_entries_drop_out() {
        assert_eq!(compose_font_stack(" , ", &["A"]), vec!["A".to_owned()]);
    }
}
