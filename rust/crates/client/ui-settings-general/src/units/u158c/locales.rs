//! `settings` dictionary access (`locales.ts`).
//!
//! The complete eight-language tables were already landed by the package-root
//! unit before this gap-fill lane. They are re-exported rather than duplicated;
//! this module owns the namespace contract and the exact `{name}` substitution
//! behavior used by the TypeScript locale service.

use dsh_ui_prelude::Locale;

pub use crate::units::u158a::locales::{KEYS, lookup};

/// Dictionary namespace registered by this plugin.
pub const NAMESPACE: &str = "settings";

/// Whether a key belongs to the zh key-set source of truth.
pub fn is_settings_key(key: &str) -> bool {
    KEYS.contains(&key)
}

/// Translate one owned key. Unknown keys stay visible in the same
/// `namespace:key` form used by the native catalog rather than rendering an
/// empty string.
pub fn copy(locale: Locale, key: &str) -> String {
    lookup(locale, key)
        .or_else(|| lookup(Locale::En, key))
        .or_else(|| lookup(Locale::Zh, key))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{NAMESPACE}:{key}"))
}

/// Translate and substitute every `{name}` placeholder. JavaScript template
/// interpolation stringifies numbers before substitution; callers pass the
/// already stringified value here, keeping this function locale-independent.
pub fn copy_with(locale: Locale, key: &str, args: &[(&str, String)]) -> String {
    let mut text = copy(locale, key);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Format a JavaScript finite number in the form relevant to updater percent
/// interpolation: integral values have no `.0` suffix while fractional values
/// use Rust's shortest round-trip decimal representation, matching JS for the
/// finite percentages produced by the desktop bridge.
pub fn number_text(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_keys_exist_in_every_locale_and_substitute() {
        for locale in Locale::ALL {
            for key in KEYS {
                assert!(lookup(locale, key).is_some(), "{locale:?} missing {key}");
            }
        }
        assert_eq!(
            copy_with(
                Locale::En,
                "general.currentVersion",
                &[("version", "2026.1.2".into())]
            ),
            "Current version: 2026.1.2"
        );
        assert_eq!(copy(Locale::En, "missing.key"), "settings:missing.key");
    }

    #[test]
    fn number_text_uses_javascript_percent_spelling() {
        assert_eq!(number_text(0.0), "0");
        assert_eq!(number_text(42.0), "42");
        assert_eq!(number_text(42.5), "42.5");
    }

    fn quoted_strings(source: &str) -> Vec<String> {
        let mut strings = Vec::new();
        let mut chars = source.chars();
        while let Some(ch) = chars.next() {
            if ch != '"' {
                continue;
            }
            let mut text = String::new();
            let mut escaped = false;
            for next in chars.by_ref() {
                if escaped {
                    text.push(next);
                    escaped = false;
                    continue;
                }
                match next {
                    '\\' => escaped = true,
                    '"' => break,
                    _ => text.push(next),
                }
            }
            strings.push(text);
        }
        strings
    }

    fn settings_key_shaped(text: &str) -> bool {
        matches!(
            text,
            "trigger" | "shortcut.open" | "title" | "close" | "openDocument" | "openDocument.error"
        ) || [
            "desktop.",
            "general.",
            "developerTools.",
            "connection.",
            "hostRelease.",
        ]
        .iter()
        .any(|prefix| text.starts_with(prefix))
    }

    #[test]
    fn static_locale_key_references_are_owned() {
        let sources = [
            ("u158a/mod.rs", include_str!("../u158a/mod.rs")),
            ("u158b/views.rs", include_str!("../u158b/views.rs")),
            (
                "u158b/update_indicator.rs",
                include_str!("../u158b/update_indicator.rs"),
            ),
            (
                "u158b/desktop_channel_source.rs",
                include_str!("../u158b/desktop_channel_source.rs"),
            ),
            (
                "dsh-gpui/main.rs",
                include_str!("../../../../../../apps/dsh-gpui/src/main.rs"),
            ),
        ];
        for (name, source) in sources {
            for key in quoted_strings(source)
                .into_iter()
                .filter(|text| settings_key_shaped(text))
            {
                assert!(
                    is_settings_key(&key),
                    "{name} references unknown settings locale key {key}"
                );
            }
        }
    }
}
