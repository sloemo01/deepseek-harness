//! Typed browser copy keys and locale selection.
//!
//! Feature crates register their dictionaries in the shared catalog. Shell code
//! addresses copy through this closed key set instead of embedding product text
//! at render sites; interpolation and fallback remain owned by the catalog.

use dsh_ui_prelude::{Catalog, Locale, gpui::SharedString};

/// Typed copy keys consumed by browser shell presentation and accessibility metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BrowserCopyKey {
    ChatView,
    ImageOpen,
    ImageLoading,
    ImageFailed,
    ImageDialog,
    ImageClose,
    LoadingHistory,
    LoadOlder,
    LoadingOlder,
    ProcessingOlder,
    RetryOlder,
    HistoryStart,
    ToBottom,
    TurnNavigationLabel,
    TurnNavigationJump,
    TurnNavigationJumpLoad,
}

impl BrowserCopyKey {
    /// Every typed browser-shell copy key, in declaration order.
    pub const ALL: [Self; 16] = [
        Self::ChatView,
        Self::ImageOpen,
        Self::ImageLoading,
        Self::ImageFailed,
        Self::ImageDialog,
        Self::ImageClose,
        Self::LoadingHistory,
        Self::LoadOlder,
        Self::LoadingOlder,
        Self::ProcessingOlder,
        Self::RetryOlder,
        Self::HistoryStart,
        Self::ToBottom,
        Self::TurnNavigationLabel,
        Self::TurnNavigationJump,
        Self::TurnNavigationJumpLoad,
    ];
}

impl BrowserCopyKey {
    /// `(namespace, key)` in the generated client dictionaries.
    pub const fn dictionary_key(self) -> (&'static str, &'static str) {
        use BrowserCopyKey::*;
        match self {
            ChatView => ("chat", "view.chat"),
            ImageOpen => ("chat", "image.open"),
            ImageLoading => ("chat", "image.loading"),
            ImageFailed => ("chat", "image.failed"),
            ImageDialog => ("chat", "image.dialog"),
            ImageClose => ("chat", "image.close"),
            LoadingHistory => ("chat", "chat.loadingHistory"),
            LoadOlder => ("chat", "chat.loadOlder"),
            LoadingOlder => ("chat", "chat.loadingOlder"),
            ProcessingOlder => ("chat", "chat.processingOlder"),
            RetryOlder => ("chat", "chat.retryOlder"),
            HistoryStart => ("chat", "chat.historyStart"),
            ToBottom => ("chat", "chat.toBottom"),
            TurnNavigationLabel => ("chat", "chat.turnNavigation.label"),
            TurnNavigationJump => ("chat", "chat.turnNavigation.jump"),
            TurnNavigationJumpLoad => ("chat", "chat.turnNavigation.jumpLoad"),
        }
    }
}

/// Resolve the active browser locale using the oracle ordering: a registered
/// explicit Host preference first, then each browser/system tag in order. Every
/// tag tries an exact id before its primary subtag; English is the terminal
/// fallback when nothing registered matches.
pub fn resolve_browser_locale(preference: Option<&str>, languages: &[&str]) -> Locale {
    let match_tag = |tag: &str| {
        let requested = tag.to_ascii_lowercase();
        Locale::ALL
            .into_iter()
            .find(|locale| locale.code() == requested)
            .or_else(|| {
                let primary = requested.split('-').next().unwrap_or_default();
                Locale::ALL
                    .into_iter()
                    .find(|locale| locale.code().split('-').next() == Some(primary))
            })
    };
    preference
        .and_then(|tag| match_tag(tag))
        .or_else(|| languages.iter().find_map(|tag| match_tag(tag)))
        .unwrap_or_default()
}

/// Browser-shell localization owner. The catalog is value state, so locale
/// changes are explicit and testable without a toolkit application global.
///
/// Memory contract: the generated lookup table is immutable and finite after
/// construction, contains no user/content cache, and is dropped with this
/// owner. The type deliberately is not `Clone`: cloning would copy the whole
/// generated catalog and turn renderer/object duplication into hidden linear
/// memory growth. Browser shell code creates one owner and passes references.
pub struct BrowserLocalizer {
    catalog: Catalog,
}

impl BrowserLocalizer {
    pub fn new(locale: Locale) -> Self {
        Self {
            catalog: Catalog::new(locale),
        }
    }

    pub fn detect() -> Self {
        Self::new(Locale::detect())
    }

    /// Construct from the Host preference and browser/system language order.
    pub fn select(preference: Option<&str>, languages: &[&str]) -> Self {
        Self::new(resolve_browser_locale(preference, languages))
    }

    pub fn locale(&self) -> Locale {
        self.catalog.locale()
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.catalog.set_locale(locale);
    }

    /// Resolve typed product copy. Missing-key fallback intentionally stays the
    /// catalog contract (the key itself), never an English string copied here.
    pub fn text(&self, key: BrowserCopyKey) -> SharedString {
        let (namespace, key) = key.dictionary_key();
        self.catalog.t(namespace, key)
    }

    /// Resolve typed product copy with `{name}` substitutions.
    pub fn text_with(&self, key: BrowserCopyKey, args: &[(&str, &str)]) -> SharedString {
        let (namespace, key) = key.dictionary_key();
        self.catalog.t_with(namespace, key, args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_selection_matches_preference_then_ordered_browser_tags() {
        assert_eq!(
            resolve_browser_locale(Some("fr-FR"), &["zh-CN"]),
            Locale::Fr
        );
        assert_eq!(resolve_browser_locale(None, &["pt-BR"]), Locale::Pt);
        assert_eq!(
            resolve_browser_locale(Some("not-a-locale"), &["und", "zh-CN"]),
            Locale::Zh
        );
        assert_eq!(resolve_browser_locale(None, &["und"]), Locale::En);
        assert_eq!(
            BrowserLocalizer::select(None, &["ja-JP"]).locale(),
            Locale::Ja
        );
    }

    #[test]
    fn typed_copy_resolves_in_the_selected_locale() {
        let mut localizer = BrowserLocalizer::new(Locale::En);
        assert_eq!(localizer.text(BrowserCopyKey::ChatView), "Chat");
        assert_eq!(
            localizer.text(BrowserCopyKey::TurnNavigationLabel),
            "Turn navigation"
        );
        localizer.set_locale(Locale::Zh);
        assert_eq!(localizer.text(BrowserCopyKey::ChatView), "对话");
        assert_eq!(
            localizer.text(BrowserCopyKey::TurnNavigationLabel),
            "轮次导航"
        );
        assert_eq!(
            localizer.text_with(BrowserCopyKey::TurnNavigationJump, &[("turn", "3")]),
            "跳转到第 3 轮"
        );
    }

    #[test]
    fn every_typed_key_exists_in_every_shipped_locale() {
        let keys = BrowserCopyKey::ALL;
        for key in keys {
            let (namespace, dictionary_key) = key.dictionary_key();
            for locale in Locale::ALL {
                let localizer = BrowserLocalizer::new(locale);
                let resolved = localizer.catalog.t(namespace, dictionary_key);
                assert_ne!(
                    resolved,
                    dictionary_key,
                    "missing {namespace}:{dictionary_key} for {}",
                    locale.code()
                );
            }
        }
    }
}
