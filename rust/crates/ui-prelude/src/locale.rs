//! GPUI-facing localization adapter over the platform-neutral message catalog.

use gpui::{App, Global, SharedString};

use dsh_client_ui_core::locale::MessageCatalog;
pub use dsh_client_ui_core::locale::{Locale, PresentationCopy, ns};

/// Global message catalog; lookups fall back to English, then the zh key-set source.
pub struct Catalog {
    core: MessageCatalog,
}

impl Global for Catalog {}

impl Catalog {
    pub fn new(locale: Locale) -> Self {
        Self {
            core: MessageCatalog::new(locale),
        }
    }

    pub fn init(cx: &mut App, locale: Locale) {
        cx.set_global(Self::new(locale));
    }

    pub fn locale(&self) -> Locale {
        self.core.locale()
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.core.set_locale(locale);
    }

    pub fn lookup(&self, namespace: &str, key: &str) -> Option<&'static str> {
        self.core.lookup(namespace, key)
    }

    /// Translate; a missing key renders as `namespace:key` so gaps stay visible.
    pub fn t(&self, namespace: &str, key: &str) -> SharedString {
        self.core.text(namespace, key).into()
    }

    /// Translate and substitute `{name}` placeholders.
    pub fn t_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> SharedString {
        self.core.text_with(namespace, key, args).into()
    }

    /// Platform-neutral catalog access for adapter code that does not need GPUI strings.
    pub fn neutral(&self) -> &MessageCatalog {
        &self.core
    }
}

/// `t(namespace, key)` from any GPUI context.
pub trait Localize {
    fn t(&self, namespace: &str, key: &str) -> SharedString;
}

impl Localize for App {
    fn t(&self, namespace: &str, key: &str) -> SharedString {
        self.global::<Catalog>().t(namespace, key)
    }
}

/// Copy lookup independent of an installed GPUI application global.
pub trait PresentationLocalizer {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString;
}

impl PresentationLocalizer for Catalog {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString {
        key.resolve(self.neutral()).into()
    }
}

impl PresentationLocalizer for Locale {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString {
        Catalog::new(*self).presentation_copy(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PresentationCopy::*;

    #[test]
    fn fallback_order_is_active_english_then_zh_source() {
        let mut c = Catalog::new(Locale::En);
        assert_eq!(c.lookup("common", "copy"), Some("Copy"));
        c.set_locale(Locale::Zh);
        assert_eq!(c.lookup("common", "copy"), Some("复制"));
        assert!(c.t("common", "missing").contains("missing"));
    }

    #[test]
    fn presentation_keys_exist_in_every_language() {
        let english = Locale::En;
        let catalog = Catalog::new(Locale::En);
        for key in [
            ComposerPlaceholder,
            ComposerSteerQueue,
            Send,
            Queue,
            Steer,
            Stop,
            Copy,
            Copied,
            CodeBlock,
            WrapLines,
            UnwrapLines,
            Footnotes,
        ] {
            let copy = english.presentation_copy(key);
            assert_eq!(copy, catalog.presentation_copy(key));
            assert!(!copy.contains(':'));
        }
        assert_eq!(english.presentation_copy(Send), "Send message");
        let zh = Catalog::new(Locale::Zh);
        assert_eq!(zh.presentation_copy(CodeBlock), "代码块");
    }
}
