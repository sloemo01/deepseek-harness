//! Notion account copy in every language shipped by the Web app.
//!
//! Ported verbatim from `packages/connector/notion/src/locales.ts`. The
//! account service owns shared status/action copy; these strings are the
//! connector-owned title, activation, detail, confirmation, and notice text.

use serde::Serialize;

/// One user-visible string in every shipped language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ShippedText {
    pub zh: &'static str,
    pub en: &'static str,
    pub ja: &'static str,
    pub es: &'static str,
    pub fr: &'static str,
    pub de: &'static str,
    pub ru: &'static str,
    pub pt: &'static str,
}

impl ShippedText {
    /// All languages the Web app ships, in the oracle's declaration order.
    pub const LANGUAGES: [&'static str; 8] = ["zh", "en", "ja", "es", "fr", "de", "ru", "pt"];

    /// Read one shipped translation by language code.
    pub fn get(&self, language: &str) -> Option<&'static str> {
        Some(match language {
            "zh" => self.zh,
            "en" => self.en,
            "ja" => self.ja,
            "es" => self.es,
            "fr" => self.fr,
            "de" => self.de,
            "ru" => self.ru,
            "pt" => self.pt,
            _ => return None,
        })
    }
}

const fn text(
    zh: &'static str,
    en: &'static str,
    ja: &'static str,
    es: &'static str,
    fr: &'static str,
    de: &'static str,
    ru: &'static str,
    pt: &'static str,
) -> ShippedText {
    ShippedText {
        zh,
        en,
        ja,
        es,
        fr,
        de,
        ru,
        pt,
    }
}

/// The activation prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationCopy {
    pub title: ShippedText,
    pub body: ShippedText,
}

/// The detail lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailCopy {
    pub disconnected: ShippedText,
    pub waiting_browser: ShippedText,
    pub authorizing: ShippedText,
    pub connecting: ShippedText,
    pub connected: ShippedText,
    pub rejected: ShippedText,
    pub scope: ShippedText,
}

/// The sign-out confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignOutCopy {
    pub title: ShippedText,
    pub body: ShippedText,
}

/// The browser notices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeCopy {
    pub connected: ShippedText,
    pub signed_out: ShippedText,
}

/// Connector-owned MCP account copy, exactly matching `McpAccountCopy<ShippedText>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAccountCopy {
    pub title: ShippedText,
    pub connect: ShippedText,
    pub activation: ActivationCopy,
    pub detail: DetailCopy,
    pub sign_out: SignOutCopy,
    pub notice: NoticeCopy,
}

/// Notion's account text in every shipped language.
pub const COPY: McpAccountCopy = McpAccountCopy {
    title: text(
        "Notion 账号",
        "Notion account",
        "Notion アカウント",
        "Cuenta de Notion",
        "Compte Notion",
        "Notion-Konto",
        "Аккаунт Notion",
        "Conta do Notion",
    ),
    connect: text(
        "连接 Notion",
        "Connect Notion",
        "Notion を接続",
        "Conectar Notion",
        "Connecter Notion",
        "Notion verbinden",
        "Подключить Notion",
        "Conectar Notion",
    ),
    activation: ActivationCopy {
        title: text(
            "连接 Notion 账号",
            "Connect your Notion account",
            "Notion アカウントを接続",
            "Conecte su cuenta de Notion",
            "Connectez votre compte Notion",
            "Notion-Konto verbinden",
            "Подключите аккаунт Notion",
            "Conecte sua conta do Notion",
        ),
        body: text(
            "Notion 插件已开启。连接你的 Notion 账号后，就可以在对话中使用它。",
            "The Notion plugin is on. Connect your Notion account to use it in conversations.",
            "Notion プラグインがオンになりました。Notion アカウントを接続すると、会話の中で使用できます。",
            "El complemento de Notion está activado. Conecte su cuenta de Notion para usarlo en las conversaciones.",
            "Le plugin Notion est activé. Connectez votre compte Notion pour l’utiliser dans les conversations.",
            "Das Notion-Plugin ist aktiviert. Verbinden Sie Ihr Notion-Konto, um es in Unterhaltungen zu verwenden.",
            "Плагин Notion включён. Подключите аккаунт Notion, чтобы использовать его в беседах.",
            "O plugin do Notion está ativado. Conecte sua conta do Notion para usá-lo nas conversas.",
        ),
    },
    detail: DetailCopy {
        disconnected: text(
            "连接 Notion 账号后，可以在对话中搜索、读取和编辑你授权的页面与数据库。",
            "Connect your Notion account to search, read, and edit the pages and databases you authorize, right from a conversation.",
            "Notion アカウントを接続すると、承認したページやデータベースを会話の中から直接検索、閲覧、編集できます。",
            "Conecte su cuenta de Notion para buscar, leer y editar las páginas y bases de datos que autorice, directamente desde una conversación.",
            "Connectez votre compte Notion pour rechercher, lire et modifier les pages et bases de données que vous autorisez, directement depuis une conversation.",
            "Verbinden Sie Ihr Notion-Konto, um die von Ihnen freigegebenen Seiten und Datenbanken direkt aus einer Unterhaltung heraus zu durchsuchen, zu lesen und zu bearbeiten.",
            "Подключите аккаунт Notion, чтобы искать, читать и редактировать разрешённые вами страницы и базы данных прямо из беседы.",
            "Conecte sua conta do Notion para pesquisar, ler e editar as páginas e os bancos de dados que você autorizar, direto de uma conversa.",
        ),
        waiting_browser: text(
            "已打开 Notion 授权页面。在 Notion 中确认后，回到这里查看结果。",
            "The Notion authorization page is open. Confirm in Notion, then come back here to see the result.",
            "Notion の認可ページを開きました。Notion で確定したら、ここに戻って結果を確認してください。",
            "La página de autorización de Notion está abierta. Confirme en Notion y luego vuelva aquí para ver el resultado.",
            "La page d’autorisation Notion est ouverte. Confirmez dans Notion, puis revenez ici pour voir le résultat.",
            "Die Notion-Autorisierungsseite ist geöffnet. Bestätigen Sie in Notion und kehren Sie dann hierher zurück, um das Ergebnis zu sehen.",
            "Страница авторизации Notion открыта. Подтвердите в Notion, затем вернитесь сюда, чтобы увидеть результат.",
            "A página de autorização do Notion está aberta. Confirme no Notion e depois volte aqui para ver o resultado.",
        ),
        authorizing: text(
            "正在与 Notion 完成授权。",
            "Finishing authorization with Notion.",
            "Notion での認可を完了しています。",
            "Completando la autorización con Notion.",
            "Finalisation de l’autorisation avec Notion.",
            "Die Autorisierung mit Notion wird abgeschlossen.",
            "Завершение авторизации в Notion.",
            "Concluindo a autorização com o Notion.",
        ),
        connecting: text(
            "正在连接 Notion。",
            "Connecting to Notion.",
            "Notion に接続しています。",
            "Conectando con Notion.",
            "Connexion à Notion en cours.",
            "Verbindung mit Notion wird hergestellt.",
            "Подключение к Notion.",
            "Conectando ao Notion.",
        ),
        connected: text(
            "可以在对话中直接请 Agent 使用 Notion。",
            "Ask the agent to use Notion directly in a conversation.",
            "会話の中でエージェントに Notion の使用を直接依頼できます。",
            "Pida al agente que use Notion directamente en una conversación.",
            "Demandez à l’agent d’utiliser Notion directement dans une conversation.",
            "Bitten Sie den Agenten, Notion direkt in einer Unterhaltung zu verwenden.",
            "Попросите агента использовать Notion прямо в беседе.",
            "Peça ao agente que use o Notion diretamente em uma conversa.",
        ),
        rejected: text(
            "Notion 不再接受当前授权，请重新连接。",
            "Notion no longer accepts the current authorization. Connect again.",
            "Notion は現在の認可を受け付けなくなりました。再度接続してください。",
            "Notion ya no acepta la autorización actual. Vuelva a conectar.",
            "Notion n’accepte plus l’autorisation actuelle. Reconnectez-vous.",
            "Notion akzeptiert die aktuelle Autorisierung nicht mehr. Verbinden Sie erneut.",
            "Notion больше не принимает текущую авторизацию. Подключитесь снова.",
            "O Notion não aceita mais a autorização atual. Conecte novamente.",
        ),
        scope: text(
            "当前授权缺少所需权限。重新连接时，请在 Notion 中确认权限。",
            "The current authorization lacks required permissions. Confirm them in Notion when you connect again.",
            "現在の認可には必要な権限が不足しています。再度接続するときに、Notion で権限を確認してください。",
            "A la autorización actual le faltan permisos necesarios. Confírmelos en Notion cuando vuelva a conectar.",
            "L’autorisation actuelle ne dispose pas des permissions requises. Confirmez-les dans Notion lors de la reconnexion.",
            "Der aktuellen Autorisierung fehlen erforderliche Berechtigungen. Bestätigen Sie diese in Notion, wenn Sie erneut verbinden.",
            "Текущей авторизации не хватает нужных разрешений. Подтвердите их в Notion при повторном подключении.",
            "A autorização atual não tem as permissões necessárias. Confirme-as no Notion ao conectar novamente.",
        ),
    },
    sign_out: SignOutCopy {
        title: text(
            "退出 Notion 登录？",
            "Sign out of Notion?",
            "Notion からサインアウトしますか？",
            "¿Cerrar sesión en Notion?",
            "Se déconnecter de Notion ?",
            "Von Notion abmelden?",
            "Выйти из Notion?",
            "Sair do Notion?",
        ),
        body: text(
            "将删除 DSH 保存的 Notion 授权，之后对话中无法使用 Notion。如需在 Notion 一侧撤销连接，请到 Notion 的设置中处理。",
            "This deletes the Notion authorization DSH saved, so conversations can no longer use Notion. To revoke the connection on Notion's side, use Notion's settings.",
            "DSH が保存した Notion の認可を削除します。以後、会話の中で Notion は使用できなくなります。Notion 側で接続を取り消すには、Notion の設定から行ってください。",
            "Se eliminará la autorización de Notion que guardó DSH, por lo que las conversaciones ya no podrán usar Notion. Para revocar la conexión del lado de Notion, use la configuración de Notion.",
            "Cela supprime l’autorisation Notion enregistrée par DSH : les conversations ne pourront plus utiliser Notion. Pour révoquer la connexion côté Notion, utilisez les paramètres de Notion.",
            "Dadurch wird die von DSH gespeicherte Notion-Autorisierung gelöscht, sodass Unterhaltungen Notion nicht mehr verwenden können. Um die Verbindung auf Notion-Seite zu widerrufen, verwenden Sie die Einstellungen von Notion.",
            "Сохранённая DSH авторизация Notion будет удалена, и беседы больше не смогут использовать Notion. Чтобы отозвать подключение на стороне Notion, воспользуйтесь настройками Notion.",
            "Isso exclui a autorização do Notion salva pelo DSH, e as conversas não poderão mais usar o Notion. Para revogar a conexão no lado do Notion, use as configurações do Notion.",
        ),
    },
    notice: NoticeCopy {
        connected: text(
            "Notion 已连接",
            "Notion connected",
            "Notion を接続しました",
            "Notion conectado",
            "Notion connecté",
            "Notion verbunden",
            "Notion подключён",
            "Notion conectado",
        ),
        signed_out: text(
            "已退出 Notion 登录",
            "Signed out of Notion",
            "Notion からサインアウトしました",
            "Sesión de Notion cerrada",
            "Déconnecté de Notion",
            "Von Notion abgemeldet",
            "Выполнен выход из Notion",
            "Você saiu do Notion",
        ),
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ships_exactly_eight_languages_per_string() {
        for language in ShippedText::LANGUAGES {
            assert!(COPY.title.get(language).is_some());
        }
        assert!(COPY.title.get("ko").is_none());
    }

    #[test]
    fn representative_copy_is_verbatim() {
        assert_eq!(COPY.title.zh, "Notion 账号");
        assert_eq!(
            COPY.detail.disconnected.en,
            "Connect your Notion account to search, read, and edit the pages and databases you authorize, right from a conversation."
        );
        assert_eq!(
            COPY.sign_out.body.en,
            "This deletes the Notion authorization DSH saved, so conversations can no longer use Notion. To revoke the connection on Notion's side, use Notion's settings."
        );
        assert_eq!(COPY.notice.signed_out.pt, "Você saiu do Notion");
    }
}
