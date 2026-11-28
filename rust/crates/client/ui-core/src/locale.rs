//! Locale identity and catalog lookup types independent of a render engine.

/// Product locales supported by the TypeScript oracle.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Locale {
    De,
    #[default]
    En,
    Es,
    Fr,
    Ja,
    Pt,
    Ru,
    Zh,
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

    pub fn as_tag(self) -> &'static str {
        match self {
            Self::De => "de",
            Self::En => "en",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::Ja => "ja",
            Self::Pt => "pt",
            Self::Ru => "ru",
            Self::Zh => "zh",
        }
    }

    pub fn from_tag(tag: &str) -> Option<Self> {
        let language = tag
            .split(['-', '_'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        Some(match language.as_str() {
            "de" => Self::De,
            "en" => Self::En,
            "es" => Self::Es,
            "fr" => Self::Fr,
            "ja" => Self::Ja,
            "pt" => Self::Pt,
            "ru" => Self::Ru,
            "zh" => Self::Zh,
            _ => return None,
        })
    }

    pub fn endonym(self) -> &'static str {
        match self {
            Self::De => "Deutsch",
            Self::En => "English",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::Ja => "日本語",
            Self::Pt => "Português",
            Self::Ru => "Русский",
            Self::Zh => "中文",
        }
    }
}

/// A synchronous string catalog owned by a feature or host bundle.
pub trait LocaleCatalog {
    fn translate(&self, locale: Locale, key: &str) -> Option<&str>;
}

/// Resolve a key with locale fallback to English and then to the key itself.
pub fn translate_or_key<'a>(
    catalog: Option<&'a dyn LocaleCatalog>,
    locale: Locale,
    key: &'a str,
) -> &'a str {
    catalog
        .and_then(|catalog| catalog.translate(locale, key))
        .or_else(|| catalog.and_then(|catalog| catalog.translate(Locale::En, key)))
        .unwrap_or(key)
}
