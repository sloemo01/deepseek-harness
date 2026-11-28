//! Plugin metadata locale catalog preserved from `packages/api/remotes/locale`.
//!
//! These strings are static package metadata consumed by plugin inventory and
//! management surfaces. They are copied verbatim rather than retranslated.

/// Localized plugin metadata for the API remotes package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApiRemotesLocale {
    /// Language tag used by the TypeScript asset filename.
    pub language: &'static str,
    /// Localized plugin title.
    pub title: &'static str,
    /// Localized plugin description when the source asset provides one.
    pub description: Option<&'static str>,
}

/// German metadata asset (`locale/de.json`).
pub const DE: ApiRemotesLocale = ApiRemotesLocale {
    language: "de",
    title: "Zusammenfassung des Kunden API",
    description: Some(
        "Fasst die Serverfunktionen zusammen, die Clients durch Anwendungen zur Verfügung stehen.",
    ),
};

/// English metadata asset (`locale/en.json`).
pub const EN: ApiRemotesLocale = ApiRemotesLocale {
    language: "en",
    title: "api-remotes",
    description: None,
};

/// Spanish metadata asset (`locale/es.json`).
pub const ES: ApiRemotesLocale = ApiRemotesLocale {
    language: "es",
    title: "Resumen del cliente API",
    description: Some(
        "Resume las capacidades del servidor abiertas a los clientes por las aplicaciones.",
    ),
};

/// French metadata asset (`locale/fr.json`).
pub const FR: ApiRemotesLocale = ApiRemotesLocale {
    language: "fr",
    title: "Récapitulatif du client API",
    description: Some(
        "Résume les fonctionnalités du serveur ouvertes aux clients par les applications.",
    ),
};

/// Japanese metadata asset (`locale/ja.json`).
pub const JA: ApiRemotesLocale = ApiRemotesLocale {
    language: "ja",
    title: "クライアント API 一覧",
    description: Some("アプリがクライアントに公開するサーバー機能をまとめます。"),
};

/// Portuguese metadata asset (`locale/pt.json`).
pub const PT: ApiRemotesLocale = ApiRemotesLocale {
    language: "pt",
    title: "Resumo do cliente API",
    description: Some("Resume os recursos do servidor abertos aos clientes pelos aplicativos."),
};

/// Russian metadata asset (`locale/ru.json`).
pub const RU: ApiRemotesLocale = ApiRemotesLocale {
    language: "ru",
    title: "Сводная информация о клиенте API",
    description: Some("Обобщает возможности сервера, открытые для клиентов приложениями."),
};

/// Chinese metadata asset (`locale/zh.json`).
pub const ZH: ApiRemotesLocale = ApiRemotesLocale {
    language: "zh",
    title: "客户端 API 汇总",
    description: Some("汇总应用向客户端开放的服务端能力。"),
};

/// Every locale asset shipped by the TypeScript package, in deterministic language order.
pub const ALL: &[ApiRemotesLocale] = &[DE, EN, ES, FR, JA, PT, RU, ZH];

/// Look up one exact locale asset by its asset language tag.
pub fn get(language: &str) -> Option<ApiRemotesLocale> {
    ALL.iter().copied().find(|entry| entry.language == language)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ships_exactly_the_source_locale_assets() {
        assert_eq!(ALL.len(), 8);
        assert_eq!(get("en").unwrap().title, "api-remotes");
        assert_eq!(get("en").unwrap().description, None);
        assert_eq!(get("zh").unwrap().title, "客户端 API 汇总");
        assert!(get("en-US").is_none());
    }
}
