//! Theme identity and token data independent of a render engine.

/// User-selectable theme mode.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ThemeMode {
    Light,
    Dark,
    #[default]
    System,
}

/// Resolved color scheme.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ColorScheme {
    Light,
    Dark,
}

impl ColorScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

impl ThemeMode {
    pub fn resolve(self, system: ColorScheme) -> ColorScheme {
        match self {
            Self::Light => ColorScheme::Light,
            Self::Dark => ColorScheme::Dark,
            Self::System => system,
        }
    }
}

/// One CSS custom-property token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThemeVariable {
    pub name: &'static str,
    pub value: &'static str,
}

/// Theme token sheet. Values are CSS serialized by the owner that supplied
/// them; render adapters install them verbatim as custom properties and never
/// interpret color syntax themselves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThemeTokens {
    pub variables: &'static [ThemeVariable],
}

macro_rules! variables {
    ($($name:literal = $value:literal),+ $(,)?) => {
        &[$(ThemeVariable { name: $name, value: $value }),+]
    };
}

/// Compact built-in light token set covering the foundation primitives.
pub const LIGHT_TOKENS: ThemeTokens = ThemeTokens {
    variables: variables![
        "--dsw-alias-bg-base" = "rgb(255, 255, 255)",
        "--dsw-alias-bg-layer-1" = "rgb(255, 255, 255)",
        "--dsw-alias-bg-layer-2" = "rgb(247, 248, 250)",
        "--dsw-alias-bg-overlay" = "rgb(241, 243, 246)",
        "--dsw-alias-bg-mask-1" = "rgba(0, 0, 0, 0.24)",
        "--dsw-alias-border-l2" = "rgba(0, 0, 0, 0.1)",
        "--dsw-alias-border-l4" = "rgba(0, 0, 0, 0.16)",
        "--dsw-alias-label-primary" = "rgb(0, 0, 0)",
        "--dsw-alias-label-secondary" = "rgb(75, 79, 87)",
        "--dsw-alias-label-caption" = "rgb(128, 133, 142)",
        "--dsw-alias-label-primary-inverted" = "rgb(255, 255, 255)",
        "--dsw-alias-button-primary-fill" = "rgb(27, 27, 28)",
        "--dsw-alias-button-primary-hover" = "rgb(55, 55, 57)",
        "--dsw-alias-interactive-bg-hover" = "rgba(38, 49, 72, 0.06)",
        "--dsw-alias-link" = "rgb(65, 118, 230)",
        "--dsw-shadow-lv3" = "0 0 1px 0 rgba(0, 0, 0, 0.2), 0 0 4px 0 rgba(0, 0, 0, 0.02), 0 12px 32px 0 rgba(0, 0, 0, 0.08)",
        "--dsh-font-family-text-default" = "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Hiragino Sans GB', 'Microsoft YaHei', 'Helvetica Neue', Helvetica, Arial, sans-serif",
        "--dsh-font-family-code-default" = "'SF Mono', 'JetBrains Mono', 'Fira Code', Consolas, 'Liberation Mono', Menlo, Courier, 'PingFang SC', 'Microsoft YaHei'",
        "--dsw-font-family" = "var(--dsh-font-family-text, var(--dsh-font-family-text-default)), var(--dsh-font-family-text-default)",
        "--ds-font-family-code" = "var(--dsh-font-family-code, var(--dsh-font-family-code-default)), var(--dsh-font-family-code-default)",
    ],
};

/// Compact built-in dark token set covering the foundation primitives.
pub const DARK_TOKENS: ThemeTokens = ThemeTokens {
    variables: variables![
        "--dsw-alias-bg-base" = "rgb(21, 21, 23)",
        "--dsw-alias-bg-layer-1" = "rgb(35, 35, 36)",
        "--dsw-alias-bg-layer-2" = "rgb(43, 43, 45)",
        "--dsw-alias-bg-overlay" = "rgb(63, 63, 66)",
        "--dsw-alias-bg-mask-1" = "rgba(0, 0, 0, 0.5)",
        "--dsw-alias-border-l2" = "rgba(255, 255, 255, 0.12)",
        "--dsw-alias-border-l4" = "rgba(255, 255, 255, 0.2)",
        "--dsw-alias-label-primary" = "rgb(250, 250, 250)",
        "--dsw-alias-label-secondary" = "rgb(190, 193, 199)",
        "--dsw-alias-label-caption" = "rgb(132, 137, 146)",
        "--dsw-alias-label-primary-inverted" = "rgb(21, 21, 23)",
        "--dsw-alias-button-primary-fill" = "rgb(250, 250, 250)",
        "--dsw-alias-button-primary-hover" = "rgb(214, 217, 222)",
        "--dsw-alias-interactive-bg-hover" = "rgba(255, 255, 255, 0.08)",
        "--dsw-alias-link" = "rgb(113, 162, 255)",
        "--dsw-shadow-lv3" = "0 0 1px 0 rgba(0, 0, 0, 0.2), 0 0 4px 0 rgba(0, 0, 0, 0.02), 0 12px 32px 0 rgba(0, 0, 0, 0.08)",
        "--dsh-font-family-text-default" = "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Hiragino Sans GB', 'Microsoft YaHei', 'Helvetica Neue', Helvetica, Arial, sans-serif",
        "--dsh-font-family-code-default" = "'SF Mono', 'JetBrains Mono', 'Fira Code', Consolas, 'Liberation Mono', Menlo, Courier, 'PingFang SC', 'Microsoft YaHei'",
        "--dsw-font-family" = "var(--dsh-font-family-text, var(--dsh-font-family-text-default)), var(--dsh-font-family-text-default)",
        "--ds-font-family-code" = "var(--dsh-font-family-code, var(--dsh-font-family-code-default)), var(--dsh-font-family-code-default)",
    ],
};

impl ThemeTokens {
    pub fn for_scheme(scheme: ColorScheme) -> Self {
        match scheme {
            ColorScheme::Light => LIGHT_TOKENS,
            ColorScheme::Dark => DARK_TOKENS,
        }
    }
}

/// User font customization, applied ahead of built-in font stacks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontSettings {
    pub text_family: Option<String>,
    pub code_family: Option<String>,
    pub size_px: Option<f32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_tokens_layer_user_lists_ahead_of_builtin_stacks() {
        for tokens in [LIGHT_TOKENS, DARK_TOKENS] {
            let value = |name| {
                tokens
                    .variables
                    .iter()
                    .find(|variable| variable.name == name)
                    .map(|variable| variable.value)
                    .unwrap_or_default()
            };
            assert_eq!(
                value("--dsw-font-family"),
                "var(--dsh-font-family-text, var(--dsh-font-family-text-default)), var(--dsh-font-family-text-default)"
            );
            assert_eq!(
                value("--ds-font-family-code"),
                "var(--dsh-font-family-code, var(--dsh-font-family-code-default)), var(--dsh-font-family-code-default)"
            );
            assert!(value("--dsh-font-family-text-default").contains("-apple-system"));
            assert!(value("--dsh-font-family-code-default").contains("'SF Mono'"));
        }
    }
}
