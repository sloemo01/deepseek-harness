//! GPUI-facing localization adapter over the platform-neutral message catalog.

use gpui::{App, Global, SharedString};

use dsh_client_ui_core::locale::MessageCatalog;
pub use dsh_client_ui_core::locale::{Locale, PresentationCopy, ns};

/// Global message catalog backed by the neutral UI-core catalog.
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

    /// Translate; a missing key renders as the key itself without its namespace.
    pub fn t(&self, namespace: &str, key: &str) -> SharedString {
        self.core.text(namespace, key).into()
    }

    /// Translate and substitute `{name}` placeholders in one left-to-right pass.
    pub fn t_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> SharedString {
        self.core.text_with(namespace, key, args).into()
    }

    /// Registered runtime namespaces embedded from the client oracle.
    pub fn namespaces(&self) -> &'static [&'static str] {
        self.core.namespaces()
    }

    /// Platform-neutral catalog access for adapter code that does not need GPUI strings.
    pub fn neutral(&self) -> &MessageCatalog {
        &self.core
    }
}

/// The explicit plural suffix used by client callers (`n === 1 ? 'one' :
/// 'other'`). The oracle does not use locale-dependent plural categories.
pub const fn plural_suffix(count: u64) -> &'static str {
    if count == 1 { "one" } else { "other" }
}

/// Translation from any GPUI context.
pub trait Localize {
    fn t(&self, namespace: &str, key: &str) -> SharedString;

    fn t_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> SharedString;
}

impl Localize for App {
    fn t(&self, namespace: &str, key: &str) -> SharedString {
        self.global::<Catalog>().t(namespace, key)
    }

    fn t_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> SharedString {
        self.global::<Catalog>().t_with(namespace, key, args)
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

/// Use the repository's English catalog when no locale has been selected.
#[derive(Clone, Copy, Default)]
pub struct EnglishPresentation;

impl PresentationLocalizer for EnglishPresentation {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString {
        Catalog::new(Locale::En).presentation_copy(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PresentationCopy::*;

    #[test]
    fn looks_up_and_falls_back() {
        let mut catalog = Catalog::new(Locale::En);
        assert_eq!(catalog.t(ns::SIDEBAR, "session.new.label"), "New session");
        catalog.set_locale(Locale::Zh);
        assert_eq!(catalog.t(ns::SIDEBAR, "session.new.label"), "新建会话");
        assert_eq!(
            catalog.t_with(ns::SIDEBAR, "panels.unpin", &[("name", "X")]),
            "从侧边栏取消固定X"
        );
        assert_eq!(catalog.t(ns::SIDEBAR, "missing"), "missing");
        assert_eq!(catalog.t(ns::CONVERSATION, "copy"), "复制");
        assert_eq!(Locale::from_tag("pt_BR.UTF-8"), Some(Locale::Pt));
        assert_eq!(catalog.namespaces().len(), 66);
        assert!(catalog.namespaces().contains(&"chat"));
        assert!(catalog.namespaces().contains(&"settings.models"));
    }

    #[test]
    fn plural_suffix_matches_client_callers() {
        assert_eq!(plural_suffix(1), "one");
        assert_eq!(plural_suffix(0), "other");
        assert_eq!(plural_suffix(2), "other");
    }

    #[test]
    fn uses_oracle_copy_for_composer_and_code_chrome() {
        let english = EnglishPresentation;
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
