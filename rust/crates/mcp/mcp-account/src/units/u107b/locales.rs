//! Shared localized copy for every MCP connector account section.

use std::collections::HashMap;

use crate::units::u107b::types::LocalizedText;

/// Every key of the shared MCP account copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum McpAccountKey {
    StatusChecking,
    StatusDisconnected,
    StatusWaitingBrowser,
    StatusAuthorizing,
    StatusConnecting,
    StatusConnected,
    StatusReconnect,
    StatusUnavailable,
    DetailReconnectExpired,
    DetailReconnectBinding,
    DetailUnavailable,
    HostBrowser,
    Failed,
    ActionReconnect,
    ActionOpen,
    ActionCancel,
    ActionSignOut,
    ActionReauthorize,
    ActionRetry,
    BadgeConnected,
    BadgeDisconnected,
    BadgeReconnect,
    BadgeUnavailable,
    BadgeConnecting,
}

impl McpAccountKey {
    /// The TypeScript dictionary key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StatusChecking => "status.checking",
            Self::StatusDisconnected => "status.disconnected",
            Self::StatusWaitingBrowser => "status.waiting-browser",
            Self::StatusAuthorizing => "status.authorizing",
            Self::StatusConnecting => "status.connecting",
            Self::StatusConnected => "status.connected",
            Self::StatusReconnect => "status.reconnect",
            Self::StatusUnavailable => "status.unavailable",
            Self::DetailReconnectExpired => "detail.reconnect.expired",
            Self::DetailReconnectBinding => "detail.reconnect.binding",
            Self::DetailUnavailable => "detail.unavailable",
            Self::HostBrowser => "hostBrowser",
            Self::Failed => "failed",
            Self::ActionReconnect => "action.reconnect",
            Self::ActionOpen => "action.open",
            Self::ActionCancel => "action.cancel",
            Self::ActionSignOut => "action.signOut",
            Self::ActionReauthorize => "action.reauthorize",
            Self::ActionRetry => "action.retry",
            Self::BadgeConnected => "badge.connected",
            Self::BadgeDisconnected => "badge.disconnected",
            Self::BadgeReconnect => "badge.reconnect",
            Self::BadgeUnavailable => "badge.unavailable",
            Self::BadgeConnecting => "badge.connecting",
        }
    }
}

fn localized(entries: [(&'static str, &'static str); 8]) -> LocalizedText {
    LocalizedText::Localized(
        entries
            .into_iter()
            .map(|(language, text)| (language.to_owned(), text.to_owned()))
            .collect::<HashMap<_, _>>(),
    )
}

/// The shared copy of one key in every shipped language.
pub fn text(key: McpAccountKey) -> LocalizedText {
    match key {
        McpAccountKey::StatusChecking => localized([
            ("en", "Checking connection"),
            ("zh", "正在检查连接"),
            ("ja", "接続を確認中"),
            ("es", "Comprobando la conexión"),
            ("fr", "Vérification de la connexion"),
            ("de", "Verbindung wird geprüft"),
            ("ru", "Проверка подключения"),
            ("pt", "Verificando a conexão"),
        ]),
        McpAccountKey::StatusDisconnected => localized([
            ("en", "Not connected"),
            ("zh", "未连接"),
            ("ja", "未接続"),
            ("es", "No conectado"),
            ("fr", "Non connecté"),
            ("de", "Nicht verbunden"),
            ("ru", "Не подключено"),
            ("pt", "Não conectado"),
        ]),
        McpAccountKey::StatusWaitingBrowser => localized([
            ("en", "Waiting for you to confirm in the browser"),
            ("zh", "等待你在浏览器中确认"),
            ("ja", "ブラウザーでの確認を待っています"),
            ("es", "Esperando su confirmación en el navegador"),
            ("fr", "En attente de votre confirmation dans le navigateur"),
            ("de", "Warten auf Ihre Bestätigung im Browser"),
            ("ru", "Ожидание вашего подтверждения в браузере"),
            ("pt", "Aguardando sua confirmação no navegador"),
        ]),
        McpAccountKey::StatusAuthorizing => localized([
            ("en", "Connecting"),
            ("zh", "正在连接"),
            ("ja", "接続中"),
            ("es", "Conectando"),
            ("fr", "Connexion en cours"),
            ("de", "Wird verbunden"),
            ("ru", "Подключение"),
            ("pt", "Conectando"),
        ]),
        McpAccountKey::StatusConnecting => localized([
            ("en", "Connecting"),
            ("zh", "正在连接"),
            ("ja", "接続中"),
            ("es", "Conectando"),
            ("fr", "Connexion en cours"),
            ("de", "Wird verbunden"),
            ("ru", "Подключение"),
            ("pt", "Conectando"),
        ]),
        McpAccountKey::StatusConnected => localized([
            ("en", "Connected"),
            ("zh", "已连接"),
            ("ja", "接続済み"),
            ("es", "Conectado"),
            ("fr", "Connecté"),
            ("de", "Verbunden"),
            ("ru", "Подключено"),
            ("pt", "Conectado"),
        ]),
        McpAccountKey::StatusReconnect => localized([
            ("en", "Reconnection needed"),
            ("zh", "需要重新连接"),
            ("ja", "再接続が必要です"),
            ("es", "Se necesita volver a conectar"),
            ("fr", "Reconnexion nécessaire"),
            ("de", "Erneute Verbindung erforderlich"),
            ("ru", "Требуется повторное подключение"),
            ("pt", "É necessário reconectar"),
        ]),
        McpAccountKey::StatusUnavailable => localized([
            ("en", "Cannot connect right now"),
            ("zh", "暂时无法连接"),
            ("ja", "現在接続できません"),
            ("es", "No se puede conectar en este momento"),
            ("fr", "Connexion impossible pour le moment"),
            ("de", "Verbindung gerade nicht möglich"),
            ("ru", "Сейчас не удаётся подключиться"),
            ("pt", "Não é possível conectar no momento"),
        ]),
        McpAccountKey::DetailReconnectExpired => localized([
            ("en", "The authorization has expired. Connect again."),
            ("zh", "授权已过期，请重新连接。"),
            ("ja", "認可の有効期限が切れました。再度接続してください。"),
            ("es", "La autorización ha caducado. Vuelva a conectar."),
            ("fr", "L’autorisation a expiré. Reconnectez-vous."),
            (
                "de",
                "Die Autorisierung ist abgelaufen. Verbinden Sie erneut.",
            ),
            ("ru", "Срок действия авторизации истёк. Подключитесь снова."),
            ("pt", "A autorização expirou. Conecte novamente."),
        ]),
        McpAccountKey::DetailReconnectBinding => localized([
            (
                "en",
                "The authorization no longer matches the current settings. Connect again.",
            ),
            ("zh", "授权与当前设置不再匹配，请重新连接。"),
            (
                "ja",
                "認可が現在の設定と一致しなくなりました。再度接続してください。",
            ),
            (
                "es",
                "La autorización ya no coincide con la configuración actual. Vuelva a conectar.",
            ),
            (
                "fr",
                "L’autorisation ne correspond plus aux paramètres actuels. Reconnectez-vous.",
            ),
            (
                "de",
                "Die Autorisierung passt nicht mehr zu den aktuellen Einstellungen. Verbinden Sie erneut.",
            ),
            (
                "ru",
                "Авторизация больше не соответствует текущим настройкам. Подключитесь снова.",
            ),
            (
                "pt",
                "A autorização não corresponde mais às configurações atuais. Conecte novamente.",
            ),
        ]),
        McpAccountKey::DetailUnavailable => localized([
            ("en", "The existing authorization is kept. Try again later."),
            ("zh", "已保留现有授权，可以稍后重试。"),
            (
                "ja",
                "現在の認可は保持されています。しばらくしてから再試行してください。",
            ),
            (
                "es",
                "Se conserva la autorización actual. Inténtelo de nuevo más tarde.",
            ),
            (
                "fr",
                "L’autorisation existante est conservée. Réessayez plus tard.",
            ),
            (
                "de",
                "Die bestehende Autorisierung bleibt erhalten. Versuchen Sie es später erneut.",
            ),
            (
                "ru",
                "Текущая авторизация сохранена. Повторите попытку позже.",
            ),
            (
                "pt",
                "A autorização atual foi mantida. Tente novamente mais tarde.",
            ),
        ]),
        McpAccountKey::HostBrowser => localized([
            (
                "en",
                "Authorization must be completed in a browser on the computer running DSH.",
            ),
            ("zh", "授权需要在运行 DSH 的这台电脑上的浏览器中完成。"),
            (
                "ja",
                "認可は、DSH を実行しているコンピューターのブラウザーで完了する必要があります。",
            ),
            (
                "es",
                "La autorización debe completarse en un navegador de la computadora donde se ejecuta DSH.",
            ),
            (
                "fr",
                "L’autorisation doit être effectuée dans un navigateur de l’ordinateur qui exécute DSH.",
            ),
            (
                "de",
                "Die Autorisierung muss in einem Browser auf dem Computer abgeschlossen werden, auf dem DSH läuft.",
            ),
            (
                "ru",
                "Авторизацию нужно завершить в браузере на компьютере, где запущен DSH.",
            ),
            (
                "pt",
                "A autorização deve ser concluída em um navegador no computador que executa o DSH.",
            ),
        ]),
        McpAccountKey::Failed => localized([
            ("en", "Authorization was not completed. Try again."),
            ("zh", "授权未完成，请重试"),
            ("ja", "認可が完了しませんでした。もう一度お試しください。"),
            ("es", "La autorización no se completó. Inténtelo de nuevo."),
            ("fr", "L’autorisation n’a pas abouti. Réessayez."),
            (
                "de",
                "Die Autorisierung wurde nicht abgeschlossen. Versuchen Sie es erneut.",
            ),
            ("ru", "Авторизация не завершена. Повторите попытку."),
            ("pt", "A autorização não foi concluída. Tente novamente."),
        ]),
        McpAccountKey::ActionReconnect => localized([
            ("en", "Connect again"),
            ("zh", "重新连接"),
            ("ja", "再接続"),
            ("es", "Volver a conectar"),
            ("fr", "Se reconnecter"),
            ("de", "Erneut verbinden"),
            ("ru", "Подключить снова"),
            ("pt", "Conectar novamente"),
        ]),
        McpAccountKey::ActionOpen => localized([
            ("en", "Open authorization page"),
            ("zh", "打开授权页面"),
            ("ja", "認可ページを開く"),
            ("es", "Abrir página de autorización"),
            ("fr", "Ouvrir la page d’autorisation"),
            ("de", "Autorisierungsseite öffnen"),
            ("ru", "Открыть страницу авторизации"),
            ("pt", "Abrir página de autorização"),
        ]),
        McpAccountKey::ActionCancel => localized([
            ("en", "Cancel"),
            ("zh", "取消"),
            ("ja", "キャンセル"),
            ("es", "Cancelar"),
            ("fr", "Annuler"),
            ("de", "Abbrechen"),
            ("ru", "Отмена"),
            ("pt", "Cancelar"),
        ]),
        McpAccountKey::ActionSignOut => localized([
            ("en", "Sign out"),
            ("zh", "退出登录"),
            ("ja", "サインアウト"),
            ("es", "Cerrar sesión"),
            ("fr", "Se déconnecter"),
            ("de", "Abmelden"),
            ("ru", "Выйти"),
            ("pt", "Sair"),
        ]),
        McpAccountKey::ActionReauthorize => localized([
            ("en", "Authorize again"),
            ("zh", "重新授权"),
            ("ja", "再認可"),
            ("es", "Volver a autorizar"),
            ("fr", "Autoriser à nouveau"),
            ("de", "Erneut autorisieren"),
            ("ru", "Авторизовать заново"),
            ("pt", "Autorizar novamente"),
        ]),
        McpAccountKey::ActionRetry => localized([
            ("en", "Retry"),
            ("zh", "重试"),
            ("ja", "再試行"),
            ("es", "Reintentar"),
            ("fr", "Réessayer"),
            ("de", "Erneut versuchen"),
            ("ru", "Повторить"),
            ("pt", "Tentar novamente"),
        ]),
        McpAccountKey::BadgeConnected => localized([
            ("en", "Connected"),
            ("zh", "已连接"),
            ("ja", "接続済み"),
            ("es", "Conectado"),
            ("fr", "Connecté"),
            ("de", "Verbunden"),
            ("ru", "Подключено"),
            ("pt", "Conectado"),
        ]),
        McpAccountKey::BadgeDisconnected => localized([
            ("en", "Not connected"),
            ("zh", "未连接"),
            ("ja", "未接続"),
            ("es", "No conectado"),
            ("fr", "Non connecté"),
            ("de", "Nicht verbunden"),
            ("ru", "Не подключено"),
            ("pt", "Não conectado"),
        ]),
        McpAccountKey::BadgeReconnect => localized([
            ("en", "Reconnect"),
            ("zh", "需要重新连接"),
            ("ja", "要再接続"),
            ("es", "Reconectar"),
            ("fr", "À reconnecter"),
            ("de", "Neu verbinden"),
            ("ru", "Переподключить"),
            ("pt", "Reconectar"),
        ]),
        McpAccountKey::BadgeUnavailable => localized([
            ("en", "Unavailable"),
            ("zh", "暂时无法连接"),
            ("ja", "利用不可"),
            ("es", "No disponible"),
            ("fr", "Indisponible"),
            ("de", "Nicht verfügbar"),
            ("ru", "Недоступно"),
            ("pt", "Indisponível"),
        ]),
        McpAccountKey::BadgeConnecting => localized([
            ("en", "Connecting"),
            ("zh", "连接中"),
            ("ja", "接続中"),
            ("es", "Conectando"),
            ("fr", "Connexion en cours"),
            ("de", "Wird verbunden"),
            ("ru", "Подключение"),
            ("pt", "Conectando"),
        ]),
    }
}
