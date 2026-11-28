//! Plugin metadata locale catalog preserved from `packages/experimental/cua-bundle/locale`.
//!
//! The TypeScript package supplies these JSON files as static package assets.
//! The Rust port keeps their user-visible strings and detail-document paths
//! verbatim for the plugin-metadata integration layer.

/// Localized plugin metadata for the Computer Use bundle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CuaBundleLocale {
    /// Language tag used by the TypeScript asset filename.
    pub language: &'static str,
    /// Localized plugin title.
    pub title: &'static str,
    /// Localized plugin description.
    pub description: &'static str,
    /// Detail document path relative to the package root.
    pub detail: &'static str,
}

/// German metadata asset (`locale/de.json`).
pub const DE: CuaBundleLocale = CuaBundleLocale {
    language: "de",
    title: "Computernutzung",
    description: "Erlaubt dem Agenten, Anwendungen auf Ihrem Computer direkt zu bedienen.",
    detail: "docs/DETAIL.md",
};

/// English metadata asset (`locale/en.json`).
pub const EN: CuaBundleLocale = CuaBundleLocale {
    language: "en",
    title: "Computer use",
    description: "Allow the agent to directly control applications on your computer.",
    detail: "docs/DETAIL.md",
};

/// Spanish metadata asset (`locale/es.json`).
pub const ES: CuaBundleLocale = CuaBundleLocale {
    language: "es",
    title: "Uso de la computadora",
    description: "Permite que el agente controle directamente las aplicaciones de tu equipo.",
    detail: "docs/DETAIL.md",
};

/// French metadata asset (`locale/fr.json`).
pub const FR: CuaBundleLocale = CuaBundleLocale {
    language: "fr",
    title: "Utilisation de l'ordinateur",
    description: "Permet à l’agent de contrôler directement les applications de votre ordinateur.",
    detail: "docs/DETAIL.md",
};

/// Japanese metadata asset (`locale/ja.json`).
pub const JA: CuaBundleLocale = CuaBundleLocale {
    language: "ja",
    title: "Computer Use",
    description: "エージェントがパソコン上のアプリを直接操作できるようにします。",
    detail: "docs/DETAIL.md",
};

/// Portuguese metadata asset (`locale/pt.json`).
pub const PT: CuaBundleLocale = CuaBundleLocale {
    language: "pt",
    title: "Uso do computador",
    description: "Permite que o agente controle diretamente os aplicativos do seu computador.",
    detail: "docs/DETAIL.md",
};

/// Russian metadata asset (`locale/ru.json`).
pub const RU: CuaBundleLocale = CuaBundleLocale {
    language: "ru",
    title: "Использование компьютера",
    description: "Позволяет агенту напрямую управлять приложениями на вашем компьютере.",
    detail: "docs/DETAIL.md",
};

/// Chinese metadata asset (`locale/zh.json`).
pub const ZH: CuaBundleLocale = CuaBundleLocale {
    language: "zh",
    title: "Computer Use",
    description: "允许 agent 直接操作电脑上的应用程序。",
    detail: "docs/DETAIL.zh.md",
};

/// Every locale asset shipped by the TypeScript package, in deterministic language order.
pub const ALL: &[CuaBundleLocale] = &[DE, EN, ES, FR, JA, PT, RU, ZH];

/// Look up one exact locale asset by its asset language tag.
pub fn get(language: &str) -> Option<CuaBundleLocale> {
    ALL.iter().copied().find(|entry| entry.language == language)
}
