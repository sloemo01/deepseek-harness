//! Localized copy from the client locale dictionaries (`common`, `sidebar`, `conversation`).

use std::collections::HashMap;

use gpui::{App, Global, SharedString};

use crate::generated::locales::MESSAGES;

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

    /// The first supported language from `LC_ALL`, `LC_MESSAGES`, `LANG`; English otherwise.
    pub fn detect() -> Self {
        ["DSH_LOCALE", "LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|v| Self::from_tag(&v))
            .unwrap_or_default()
    }
}

/// Global message catalog; lookups fall back to English, then the zh key-set source.
pub struct Catalog {
    locale: Locale,
    table: HashMap<(&'static str, &'static str, &'static str), &'static str>,
}

impl Global for Catalog {}

impl Catalog {
    pub fn new(locale: Locale) -> Self {
        let table = MESSAGES
            .iter()
            .map(|(n, l, k, m)| ((*n, *l, *k), *m))
            .collect();
        Self { locale, table }
    }

    pub fn init(cx: &mut App, locale: Locale) {
        cx.set_global(Self::new(locale));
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
    pub fn t(&self, namespace: &str, key: &str) -> SharedString {
        match self.lookup(namespace, key) {
            Some(message) => message.into(),
            None => format!("{namespace}:{key}").into(),
        }
    }

    /// Translate and substitute `{name}` placeholders.
    pub fn t_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> SharedString {
        let mut message = self.t(namespace, key).to_string();
        for (name, value) in args {
            message = message.replace(&format!("{{{name}}}"), value);
        }
        message.into()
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

/// Composer chrome and Markdown actions shared by native presentation components.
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
}

/// Copy lookup independent of an installed GPUI application global.
pub trait PresentationLocalizer {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString;
}

impl PresentationLocalizer for Catalog {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString {
        let (namespace, key) = key.key();
        self.t(namespace, key)
    }
}

/// Use the repository's English catalog when no locale has been selected.
#[derive(Clone, Copy, Default)]
pub struct EnglishPresentation;

impl PresentationLocalizer for EnglishPresentation {
    fn presentation_copy(&self, key: PresentationCopy) -> SharedString {
        let (namespace, key) = key.key();
        MESSAGES
            .iter()
            .find(|&&(n, language, k, _)| n == namespace && language == "en" && k == key)
            .map_or_else(
                || format!("{namespace}:{key}").into(),
                |&(_, _, _, text)| text.into(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_and_falls_back() {
        let mut c = Catalog::new(Locale::En);
        assert_eq!(c.t(ns::SIDEBAR, "session.new.label"), "New session");
        c.set_locale(Locale::Zh);
        assert_eq!(c.t(ns::SIDEBAR, "session.new.label"), "新建会话");
        assert_eq!(
            c.t_with(ns::SIDEBAR, "panels.unpin", &[("name", "X")]),
            "从侧边栏取消固定X"
        );
        assert_eq!(c.t(ns::SIDEBAR, "missing"), "sidebar:missing");
        assert_eq!(Locale::from_tag("pt_BR.UTF-8"), Some(Locale::Pt));
    }

    #[test]
    fn uses_oracle_copy_for_composer_and_code_chrome() {
        use PresentationCopy::*;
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
