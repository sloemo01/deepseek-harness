//! `settings` dictionary access (`locales.ts`).
//!
//! The complete eight-language tables were already landed by the package-root
//! unit before this gap-fill lane. They are re-exported rather than duplicated;
//! this module owns the namespace contract and the exact `{name}` substitution
//! behavior used by the TypeScript locale service.

pub use crate::units::u158a::locales::{KEYS, lookup};
// The canonical non-panicking translate implementation lives in u158a next to
// the dictionary tables; re-exported here rather than duplicated.
pub use crate::units::u158a::{copy, copy_with};

/// Dictionary namespace registered by this plugin.
pub const NAMESPACE: &str = "settings";

/// Whether a key belongs to the zh key-set source of truth.
pub fn is_settings_key(key: &str) -> bool {
    KEYS.contains(&key)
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
    use dsh_ui_prelude::Locale;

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
}
