//! Plugin metadata locale catalog preserved from `packages/api/session-controller/locale`.
//!
//! The TypeScript package supplies these files as static package assets.  They
//! are data, not translated endpoint behavior, so the Rust port keeps the
//! strings verbatim for the plugin-metadata integration layer.

/// Localized plugin metadata for the Session Controller package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionControllerLocale {
    /// BCP-47-style language tag used by the TypeScript asset filename.
    pub language: &'static str,
    /// Localized plugin title.
    pub title: &'static str,
    /// Localized plugin description when the source asset provides one.
    pub description: Option<&'static str>,
}

/// English metadata asset (`locale/en.json`).
pub const EN: SessionControllerLocale = SessionControllerLocale {
    language: "en",
    title: "api-session-controller",
    description: None,
};

/// German metadata asset (`locale/de.json`).
pub const DE: SessionControllerLocale = SessionControllerLocale {
    language: "de",
    title: "Sitzungssteuerungsschnittstelle",
    description: Some(
        "Bietet Clients Funktionen zum Lesen von Sitzungen, zur Laufsteuerung und zur Statusaktualisierung.",
    ),
};

/// Spanish metadata asset (`locale/es.json`).
pub const ES: SessionControllerLocale = SessionControllerLocale {
    language: "es",
    title: "interfaz de control de sesión",
    description: Some(
        "Proporciona capacidades de lectura de sesiones, control de ejecución y actualización de estado a los clientes.",
    ),
};

/// French metadata asset (`locale/fr.json`).
pub const FR: SessionControllerLocale = SessionControllerLocale {
    language: "fr",
    title: "interface de contrôle de session",
    description: Some(
        "Fournit des fonctionnalités de lecture de session, de contrôle d’exécution et de mise à jour de statut aux clients.",
    ),
};

/// Japanese metadata asset (`locale/ja.json`).
pub const JA: SessionControllerLocale = SessionControllerLocale {
    language: "ja",
    title: "セッション制御 API",
    description: Some("セッションの読み取り、実行制御、状態更新をクライアントに提供します。"),
};

/// Portuguese metadata asset (`locale/pt.json`).
pub const PT: SessionControllerLocale = SessionControllerLocale {
    language: "pt",
    title: "interface de controle de sessão",
    description: Some(
        "Fornece leitura de sessão, controle de execução e recursos de atualização de status aos clientes.",
    ),
};

/// Russian metadata asset (`locale/ru.json`).
pub const RU: SessionControllerLocale = SessionControllerLocale {
    language: "ru",
    title: "интерфейс управления сеансом",
    description: Some(
        "Предоставляет клиентам возможности чтения сеанса, управления запуском и обновления статуса.",
    ),
};

/// Chinese metadata asset (`locale/zh.json`).
pub const ZH: SessionControllerLocale = SessionControllerLocale {
    language: "zh",
    title: "会话控制接口",
    description: Some("向客户端提供会话读取、运行控制和状态更新能力。"),
};

/// Every locale asset shipped by the TypeScript package, in deterministic language order.
pub const ALL: &[SessionControllerLocale] = &[DE, EN, ES, FR, JA, PT, RU, ZH];

/// Look up one exact locale asset by its asset language tag.
pub fn get(language: &str) -> Option<SessionControllerLocale> {
    ALL.iter().copied().find(|entry| entry.language == language)
}
