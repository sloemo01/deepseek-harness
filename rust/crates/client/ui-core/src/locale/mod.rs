//! Locale identity and platform-neutral message catalog lookup.

use std::collections::HashMap;

pub mod dictionaries;
mod generated;
pub mod runtime;

/// Namespaces carried by the generated tables.
pub mod ns {
    pub const COMMON: &str = "common";
    pub const SIDEBAR: &str = "sidebar";
    pub const CONVERSATION: &str = "conversation";
}

/// Supported UI languages (the `ui-theme/locale` set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Locale {
    #[default]
    En,
    Zh,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

impl Locale {
    pub const ALL: [Self; 8] = [
        Self::En,
        Self::Zh,
        Self::Ja,
        Self::Es,
        Self::Fr,
        Self::De,
        Self::Ru,
        Self::Pt,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Zh => "zh",
            Self::Ja => "ja",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Ru => "ru",
            Self::Pt => "pt",
        }
    }

    /// Match a BCP 47 / POSIX tag (`zh-CN`, `pt_BR.UTF-8`) by its primary subtag.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let primary = tag.split(['-', '_', '.']).next()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|l| l.code() == primary)
    }

    /// The first supported language from `DSH_LOCALE`, `LC_ALL`, `LC_MESSAGES`, `LANG`; English otherwise.
    pub fn detect() -> Self {
        ["DSH_LOCALE", "LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|v| Self::from_tag(&v))
            .unwrap_or_default()
    }
}

/// Message catalog; lookups fall back to English, then the zh key-set source.
#[derive(Clone, Debug)]
pub struct MessageCatalog {
    locale: Locale,
    table: HashMap<(&'static str, &'static str, &'static str), &'static str>,
}

impl MessageCatalog {
    pub fn new(locale: Locale) -> Self {
        let table = generated::MESSAGES
            .iter()
            .map(|(n, l, k, m)| ((*n, *l, *k), *m))
            .collect();
        Self { locale, table }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    pub fn lookup(&self, namespace: &str, key: &str) -> Option<&'static str> {
        [self.locale, Locale::En, Locale::Zh]
            .iter()
            .find_map(|l| self.table.get(&(namespace, l.code(), key)).copied())
    }

    /// Translate; a missing key renders as `namespace:key` so gaps stay visible.
    pub fn text(&self, namespace: &str, key: &str) -> String {
        match self.lookup(namespace, key) {
            Some(message) => message.to_owned(),
            None => format!("{namespace}:{key}"),
        }
    }

    /// Translate and substitute `{name}` placeholders.
    pub fn text_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> String {
        let mut message = self.text(namespace, key);
        for (name, value) in args {
            message = message.replace(&format!("{{{name}}}"), value);
        }
        message
    }
}

/// Composer chrome and Markdown actions shared by presentation components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationCopy {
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
}

impl PresentationCopy {
    pub const fn key(self) -> (&'static str, &'static str) {
        use PresentationCopy::*;
        match self {
            ComposerPlaceholder => (ns::CONVERSATION, "placeholder.hero"),
            ComposerSteerQueue => (ns::CONVERSATION, "placeholder.steerQueue"),
            Send => (ns::CONVERSATION, "input.send"),
            Queue => (ns::CONVERSATION, "input.send.queue"),
            Steer => (ns::CONVERSATION, "input.send.steer"),
            Stop => (ns::CONVERSATION, "input.stop"),
            Copy => (ns::COMMON, "copy"),
            Copied => (ns::COMMON, "copied"),
            CodeBlock => (ns::COMMON, "codeBlock.title"),
            WrapLines => (ns::COMMON, "codeBlock.wrap"),
            UnwrapLines => (ns::COMMON, "codeBlock.unwrap"),
            Footnotes => (ns::COMMON, "markdown.footnotes"),
        }
    }

    pub fn resolve(self, catalog: &MessageCatalog) -> String {
        let (namespace, key) = self.key();
        catalog.text(namespace, key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_order_is_active_english_then_zh_source() {
        let mut c = MessageCatalog::new(Locale::En);
        assert_eq!(c.lookup("common", "copy"), Some("Copy"));
        c.set_locale(Locale::Zh);
        assert_eq!(c.lookup("common", "copy"), Some("复制"));
        assert!(c.text("common", "missing").contains("missing"));
    }
}
