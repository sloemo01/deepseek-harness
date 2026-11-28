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

/// Global message catalog. Lookup follows the TypeScript client contract: the
/// active locale, then its built-in fallback chain (which terminates at
/// English), then the shared `common` namespace, then the key itself.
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

    fn lookup_in(&self, namespace: &str, key: &str) -> Option<&'static str> {
        [self.locale, Locale::En]
            .iter()
            .find_map(|l| self.table.get(&(namespace, l.code(), key)).copied())
    }

    pub fn lookup(&self, namespace: &str, key: &str) -> Option<&'static str> {
        self.lookup_in(namespace, key).or_else(|| {
            (namespace != ns::COMMON)
                .then(|| self.lookup_in(ns::COMMON, key))
                .flatten()
        })
    }

    /// Translate; exactly like the React locale runtime, a missing key renders
    /// as the key itself (without its namespace).
    pub fn t(&self, namespace: &str, key: &str) -> SharedString {
        match self.lookup(namespace, key) {
            Some(message) => message.into(),
            None => key.to_owned().into(),
        }
    }

    /// Translate and substitute `{name}` placeholders in one left-to-right
    /// pass. This mirrors `/\{(\w+)\}/g` in the React runtime: names are ASCII
    /// word characters, unknown placeholders remain verbatim, and substituted
    /// text is never rescanned for further placeholders.
    pub fn t_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> SharedString {
        interpolate(&self.t(namespace, key), args).into()
    }

    /// Registered runtime namespaces embedded from the client oracle.
    pub fn namespaces(&self) -> &'static [&'static str] {
        crate::generated::locales::NAMESPACES
    }
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut copied = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'{' {
            at += 1;
            continue;
        }
        let mut end = at + 1;
        while end < bytes.len() && is_word_byte(bytes[end]) {
            end += 1;
        }
        if end == at + 1 || end >= bytes.len() || bytes[end] != b'}' {
            at += 1;
            continue;
        }
        let name = &template[at + 1..end];
        out.push_str(&template[copied..at]);
        match args.iter().find(|(arg, _)| *arg == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&template[at..=end]),
        }
        at = end + 1;
        copied = at;
    }
    out.push_str(&template[copied..]);
    out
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
            .map_or_else(|| key.to_owned().into(), |&(_, _, _, text)| text.into())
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
        assert_eq!(c.t(ns::SIDEBAR, "missing"), "missing");
        assert_eq!(c.t(ns::CONVERSATION, "copy"), "复制");
        assert_eq!(Locale::from_tag("pt_BR.UTF-8"), Some(Locale::Pt));
        assert_eq!(c.namespaces().len(), 66);
        assert!(c.namespaces().contains(&"chat"));
        assert!(c.namespaces().contains(&"settings.models"));
    }

    #[test]
    fn interpolates_like_the_react_locale_runtime() {
        let c = Catalog::new(Locale::En);
        assert_eq!(
            c.t_with(
                ns::CONVERSATION,
                "attachment.dropDesc",
                &[("count", "4"), ("size", "10 MB")],
            ),
            "Image limit: up to 4 images, 10 MB each"
        );
        assert_eq!(
            interpolate(
                "{a} {missing} {not-word} {}",
                &[("a", "{b}"), ("b", "wrong")]
            ),
            "{b} {missing} {not-word} {}"
        );
        assert_eq!(plural_suffix(1), "one");
        assert_eq!(plural_suffix(0), "other");
        assert_eq!(plural_suffix(2), "other");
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
