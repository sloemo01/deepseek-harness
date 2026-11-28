//! Package locale metadata preserved byte-for-byte as typed Rust constants.
//!
//! These values are plugin-catalog display copy, not runtime error copy. They
//! mirror `packages/api/session-controller/locale/*.json`; integration should
//! expose them through the Rust locale registry without retranslation.

/// One localized metadata document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackageLocaleMeta {
    pub locale: &'static str,
    pub title: &'static str,
    pub description: Option<&'static str>,
}

/// All locale metadata shipped by the TypeScript package.
pub const PACKAGE_LOCALE_META: &[PackageLocaleMeta] = &[
    PackageLocaleMeta {
        locale: "de",
        title: "Sitzungssteuerungsschnittstelle",
        description: Some(
            "Bietet Clients Funktionen zum Lesen von Sitzungen, zur Laufsteuerung und zur Statusaktualisierung.",
        ),
    },
    PackageLocaleMeta {
        locale: "en",
        title: "api-session-controller",
        description: None,
    },
    PackageLocaleMeta {
        locale: "es",
        title: "interfaz de control de sesión",
        description: Some(
            "Proporciona capacidades de lectura de sesiones, control de ejecución y actualización de estado a los clientes.",
        ),
    },
    PackageLocaleMeta {
        locale: "fr",
        title: "interface de contrôle de session",
        description: Some(
            "Fournit des fonctionnalités de lecture de session, de contrôle d’exécution et de mise à jour de statut aux clients.",
        ),
    },
    PackageLocaleMeta {
        locale: "ja",
        title: "セッション制御 API",
        description: Some("セッションの読み取り、実行制御、状態更新をクライアントに提供します。"),
    },
    PackageLocaleMeta {
        locale: "pt",
        title: "interface de controle de sessão",
        description: Some(
            "Fornece leitura de sessão, controle de execução e recursos de atualização de status aos clientes.",
        ),
    },
    PackageLocaleMeta {
        locale: "ru",
        title: "интерфейс управления сеансом",
        description: Some(
            "Предоставляет клиентам возможности чтения сеанса, управления запуском и обновления статуса.",
        ),
    },
    PackageLocaleMeta {
        locale: "zh",
        title: "会话控制接口",
        description: Some("向客户端提供会话读取、运行控制和状态更新能力。"),
    },
];
