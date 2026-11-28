//! Migration-owned browser chrome strings absent from the oracle dictionaries.
//!
//! Oracle keys remain in `generated.rs` verbatim. This overlay exists only for
//! accessibility chrome and simplified native adapter states that have no oracle
//! dictionary key; every string is still locale-owned rather than hardcoded at a
//! render site. The table is fixed-size and contains no user content.

/// `(namespace, locale, key, message)` rows for native browser chrome.
pub const BROWSER_MESSAGES: &[(&str, &str, &str, &str)] = &[
    ("conversation", "en", "native.composer.region", "Composer"),
    (
        "conversation",
        "en",
        "native.composer.hostCommandClaim",
        "Host command claim",
    ),
    (
        "conversation",
        "en",
        "native.composer.references",
        "References",
    ),
    ("conversation", "en", "native.composer.message", "Message"),
    ("conversation", "en", "native.composer.quote", "Quote"),
    (
        "conversation",
        "en",
        "native.composer.hint",
        "Enter to send · Shift+Enter for a newline",
    ),
    (
        "conversation",
        "en",
        "native.transcript",
        "Conversation transcript",
    ),
    (
        "conversation",
        "en",
        "native.showEarlier",
        "Show {count} earlier rows",
    ),
    (
        "conversation",
        "en",
        "native.emptyTranscript",
        "Start a conversation below.",
    ),
    ("conversation", "en", "native.role.user", "You"),
    ("conversation", "en", "native.role.assistant", "Assistant"),
    ("conversation", "en", "native.role.reasoning", "Reasoning"),
    ("conversation", "en", "native.role.process", "Process"),
    ("conversation", "en", "native.role.notice", "Notice"),
    ("conversation", "en", "native.role.error", "Error"),
    ("conversation", "en", "native.attachment.reading", "Reading"),
    (
        "conversation",
        "en",
        "native.attachment.uploading",
        "Uploading {loaded} bytes",
    ),
    ("conversation", "en", "native.attachment.ready", "Ready"),
    (
        "conversation",
        "en",
        "native.attachment.failed",
        "Failed: {message}",
    ),
    (
        "conversation",
        "en",
        "native.attachment.cancelled",
        "Cancelled",
    ),
    (
        "workspace",
        "en",
        "native.navigation",
        "Workspace navigation",
    ),
    ("workspace", "en", "native.workspacePath", "Workspace path"),
    (
        "workspace",
        "en",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    ("conversation", "zh", "native.composer.region", "消息编辑器"),
    (
        "conversation",
        "zh",
        "native.composer.hostCommandClaim",
        "主机命令声明",
    ),
    ("conversation", "zh", "native.composer.references", "引用"),
    ("conversation", "zh", "native.composer.message", "消息"),
    ("conversation", "zh", "native.composer.quote", "引用"),
    (
        "conversation",
        "zh",
        "native.composer.hint",
        "Enter 发送 · Shift+Enter 换行",
    ),
    ("conversation", "zh", "native.transcript", "对话记录"),
    (
        "conversation",
        "zh",
        "native.showEarlier",
        "显示 {count} 条较早消息",
    ),
    (
        "conversation",
        "zh",
        "native.emptyTranscript",
        "在下方开始对话。",
    ),
    ("conversation", "zh", "native.role.user", "你"),
    ("conversation", "zh", "native.role.assistant", "助手"),
    ("conversation", "zh", "native.role.reasoning", "推理"),
    ("conversation", "zh", "native.role.process", "过程"),
    ("conversation", "zh", "native.role.notice", "通知"),
    ("conversation", "zh", "native.role.error", "错误"),
    ("conversation", "zh", "native.attachment.reading", "读取中"),
    (
        "conversation",
        "zh",
        "native.attachment.uploading",
        "正在上传 {loaded} 字节",
    ),
    ("conversation", "zh", "native.attachment.ready", "就绪"),
    (
        "conversation",
        "zh",
        "native.attachment.failed",
        "失败：{message}",
    ),
    (
        "conversation",
        "zh",
        "native.attachment.cancelled",
        "已取消",
    ),
    ("workspace", "zh", "native.navigation", "工作区导航"),
    ("workspace", "zh", "native.workspacePath", "工作区路径"),
    (
        "workspace",
        "zh",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    (
        "conversation",
        "ja",
        "native.composer.region",
        "メッセージエディター",
    ),
    (
        "conversation",
        "ja",
        "native.composer.hostCommandClaim",
        "ホストコマンドの要求",
    ),
    ("conversation", "ja", "native.composer.references", "参照"),
    (
        "conversation",
        "ja",
        "native.composer.message",
        "メッセージ",
    ),
    ("conversation", "ja", "native.composer.quote", "引用"),
    (
        "conversation",
        "ja",
        "native.composer.hint",
        "Enterで送信 · Shift+Enterで改行",
    ),
    (
        "conversation",
        "ja",
        "native.transcript",
        "会話トランスクリプト",
    ),
    (
        "conversation",
        "ja",
        "native.showEarlier",
        "前の{count}行を表示",
    ),
    (
        "conversation",
        "ja",
        "native.emptyTranscript",
        "下で会話を開始してください。",
    ),
    ("conversation", "ja", "native.role.user", "あなた"),
    (
        "conversation",
        "ja",
        "native.role.assistant",
        "アシスタント",
    ),
    ("conversation", "ja", "native.role.reasoning", "推論"),
    ("conversation", "ja", "native.role.process", "プロセス"),
    ("conversation", "ja", "native.role.notice", "通知"),
    ("conversation", "ja", "native.role.error", "エラー"),
    (
        "conversation",
        "ja",
        "native.attachment.reading",
        "読み込み中",
    ),
    (
        "conversation",
        "ja",
        "native.attachment.uploading",
        "{loaded}バイトをアップロード中",
    ),
    ("conversation", "ja", "native.attachment.ready", "準備完了"),
    (
        "conversation",
        "ja",
        "native.attachment.failed",
        "失敗: {message}",
    ),
    (
        "conversation",
        "ja",
        "native.attachment.cancelled",
        "キャンセル済み",
    ),
    (
        "workspace",
        "ja",
        "native.navigation",
        "ワークスペースナビゲーション",
    ),
    (
        "workspace",
        "ja",
        "native.workspacePath",
        "ワークスペースパス",
    ),
    (
        "workspace",
        "ja",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    (
        "conversation",
        "es",
        "native.composer.region",
        "Editor de mensajes",
    ),
    (
        "conversation",
        "es",
        "native.composer.hostCommandClaim",
        "Reclamación de comando del host",
    ),
    (
        "conversation",
        "es",
        "native.composer.references",
        "Referencias",
    ),
    ("conversation", "es", "native.composer.message", "Mensaje"),
    ("conversation", "es", "native.composer.quote", "Cita"),
    (
        "conversation",
        "es",
        "native.composer.hint",
        "Enter para enviar · Shift+Enter para una nueva línea",
    ),
    (
        "conversation",
        "es",
        "native.transcript",
        "Transcripción de la conversación",
    ),
    (
        "conversation",
        "es",
        "native.showEarlier",
        "Mostrar {count} filas anteriores",
    ),
    (
        "conversation",
        "es",
        "native.emptyTranscript",
        "Comienza una conversación abajo.",
    ),
    ("conversation", "es", "native.role.user", "Tú"),
    ("conversation", "es", "native.role.assistant", "Asistente"),
    (
        "conversation",
        "es",
        "native.role.reasoning",
        "Razonamiento",
    ),
    ("conversation", "es", "native.role.process", "Proceso"),
    ("conversation", "es", "native.role.notice", "Aviso"),
    ("conversation", "es", "native.role.error", "Error"),
    ("conversation", "es", "native.attachment.reading", "Leyendo"),
    (
        "conversation",
        "es",
        "native.attachment.uploading",
        "Subiendo {loaded} bytes",
    ),
    ("conversation", "es", "native.attachment.ready", "Listo"),
    (
        "conversation",
        "es",
        "native.attachment.failed",
        "Error: {message}",
    ),
    (
        "conversation",
        "es",
        "native.attachment.cancelled",
        "Cancelado",
    ),
    (
        "workspace",
        "es",
        "native.navigation",
        "Navegación del espacio de trabajo",
    ),
    (
        "workspace",
        "es",
        "native.workspacePath",
        "Ruta del espacio de trabajo",
    ),
    (
        "workspace",
        "es",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    (
        "conversation",
        "fr",
        "native.composer.region",
        "Éditeur de message",
    ),
    (
        "conversation",
        "fr",
        "native.composer.hostCommandClaim",
        "Revendication de commande hôte",
    ),
    (
        "conversation",
        "fr",
        "native.composer.references",
        "Références",
    ),
    ("conversation", "fr", "native.composer.message", "Message"),
    ("conversation", "fr", "native.composer.quote", "Citation"),
    (
        "conversation",
        "fr",
        "native.composer.hint",
        "Entrée pour envoyer · Maj+Entrée pour une nouvelle ligne",
    ),
    (
        "conversation",
        "fr",
        "native.transcript",
        "Transcription de la conversation",
    ),
    (
        "conversation",
        "fr",
        "native.showEarlier",
        "Afficher {count} lignes précédentes",
    ),
    (
        "conversation",
        "fr",
        "native.emptyTranscript",
        "Commencez une conversation ci-dessous.",
    ),
    ("conversation", "fr", "native.role.user", "Vous"),
    ("conversation", "fr", "native.role.assistant", "Assistant"),
    (
        "conversation",
        "fr",
        "native.role.reasoning",
        "Raisonnement",
    ),
    ("conversation", "fr", "native.role.process", "Processus"),
    ("conversation", "fr", "native.role.notice", "Avis"),
    ("conversation", "fr", "native.role.error", "Erreur"),
    ("conversation", "fr", "native.attachment.reading", "Lecture"),
    (
        "conversation",
        "fr",
        "native.attachment.uploading",
        "Téléversement de {loaded} octets",
    ),
    ("conversation", "fr", "native.attachment.ready", "Prêt"),
    (
        "conversation",
        "fr",
        "native.attachment.failed",
        "Échec : {message}",
    ),
    (
        "conversation",
        "fr",
        "native.attachment.cancelled",
        "Annulé",
    ),
    (
        "workspace",
        "fr",
        "native.navigation",
        "Navigation de l’espace de travail",
    ),
    (
        "workspace",
        "fr",
        "native.workspacePath",
        "Chemin de l’espace de travail",
    ),
    (
        "workspace",
        "fr",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    (
        "conversation",
        "de",
        "native.composer.region",
        "Nachrichteneditor",
    ),
    (
        "conversation",
        "de",
        "native.composer.hostCommandClaim",
        "Host-Befehlsanspruch",
    ),
    (
        "conversation",
        "de",
        "native.composer.references",
        "Referenzen",
    ),
    ("conversation", "de", "native.composer.message", "Nachricht"),
    ("conversation", "de", "native.composer.quote", "Zitat"),
    (
        "conversation",
        "de",
        "native.composer.hint",
        "Eingabe zum Senden · Umschalt+Eingabe für eine neue Zeile",
    ),
    (
        "conversation",
        "de",
        "native.transcript",
        "Gesprächstranskript",
    ),
    (
        "conversation",
        "de",
        "native.showEarlier",
        "{count} ältere Zeilen anzeigen",
    ),
    (
        "conversation",
        "de",
        "native.emptyTranscript",
        "Beginnen Sie unten eine Unterhaltung.",
    ),
    ("conversation", "de", "native.role.user", "Sie"),
    ("conversation", "de", "native.role.assistant", "Assistent"),
    ("conversation", "de", "native.role.reasoning", "Reasoning"),
    ("conversation", "de", "native.role.process", "Prozess"),
    ("conversation", "de", "native.role.notice", "Hinweis"),
    ("conversation", "de", "native.role.error", "Fehler"),
    (
        "conversation",
        "de",
        "native.attachment.reading",
        "Wird gelesen",
    ),
    (
        "conversation",
        "de",
        "native.attachment.uploading",
        "{loaded} Bytes werden hochgeladen",
    ),
    ("conversation", "de", "native.attachment.ready", "Bereit"),
    (
        "conversation",
        "de",
        "native.attachment.failed",
        "Fehlgeschlagen: {message}",
    ),
    (
        "conversation",
        "de",
        "native.attachment.cancelled",
        "Abgebrochen",
    ),
    (
        "workspace",
        "de",
        "native.navigation",
        "Arbeitsbereichsnavigation",
    ),
    (
        "workspace",
        "de",
        "native.workspacePath",
        "Arbeitsbereichspfad",
    ),
    (
        "workspace",
        "de",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    (
        "conversation",
        "ru",
        "native.composer.region",
        "Редактор сообщений",
    ),
    (
        "conversation",
        "ru",
        "native.composer.hostCommandClaim",
        "Заявка команды хоста",
    ),
    ("conversation", "ru", "native.composer.references", "Ссылки"),
    ("conversation", "ru", "native.composer.message", "Сообщение"),
    ("conversation", "ru", "native.composer.quote", "Цитата"),
    (
        "conversation",
        "ru",
        "native.composer.hint",
        "Enter для отправки · Shift+Enter для новой строки",
    ),
    (
        "conversation",
        "ru",
        "native.transcript",
        "Стенограмма разговора",
    ),
    (
        "conversation",
        "ru",
        "native.showEarlier",
        "Показать {count} более ранних строк",
    ),
    (
        "conversation",
        "ru",
        "native.emptyTranscript",
        "Начните разговор ниже.",
    ),
    ("conversation", "ru", "native.role.user", "Вы"),
    ("conversation", "ru", "native.role.assistant", "Ассистент"),
    ("conversation", "ru", "native.role.reasoning", "Рассуждение"),
    ("conversation", "ru", "native.role.process", "Процесс"),
    ("conversation", "ru", "native.role.notice", "Уведомление"),
    ("conversation", "ru", "native.role.error", "Ошибка"),
    ("conversation", "ru", "native.attachment.reading", "Чтение"),
    (
        "conversation",
        "ru",
        "native.attachment.uploading",
        "Загружено {loaded} байт",
    ),
    ("conversation", "ru", "native.attachment.ready", "Готово"),
    (
        "conversation",
        "ru",
        "native.attachment.failed",
        "Ошибка: {message}",
    ),
    (
        "conversation",
        "ru",
        "native.attachment.cancelled",
        "Отменено",
    ),
    (
        "workspace",
        "ru",
        "native.navigation",
        "Навигация по рабочей области",
    ),
    (
        "workspace",
        "ru",
        "native.workspacePath",
        "Путь рабочей области",
    ),
    (
        "workspace",
        "ru",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
    (
        "conversation",
        "pt",
        "native.composer.region",
        "Editor de mensagens",
    ),
    (
        "conversation",
        "pt",
        "native.composer.hostCommandClaim",
        "Reivindicação de comando do host",
    ),
    (
        "conversation",
        "pt",
        "native.composer.references",
        "Referências",
    ),
    ("conversation", "pt", "native.composer.message", "Mensagem"),
    ("conversation", "pt", "native.composer.quote", "Citação"),
    (
        "conversation",
        "pt",
        "native.composer.hint",
        "Enter para enviar · Shift+Enter para uma nova linha",
    ),
    (
        "conversation",
        "pt",
        "native.transcript",
        "Transcrição da conversa",
    ),
    (
        "conversation",
        "pt",
        "native.showEarlier",
        "Mostrar {count} linhas anteriores",
    ),
    (
        "conversation",
        "pt",
        "native.emptyTranscript",
        "Comece uma conversa abaixo.",
    ),
    ("conversation", "pt", "native.role.user", "Você"),
    ("conversation", "pt", "native.role.assistant", "Assistente"),
    ("conversation", "pt", "native.role.reasoning", "Raciocínio"),
    ("conversation", "pt", "native.role.process", "Processo"),
    ("conversation", "pt", "native.role.notice", "Aviso"),
    ("conversation", "pt", "native.role.error", "Erro"),
    ("conversation", "pt", "native.attachment.reading", "Lendo"),
    (
        "conversation",
        "pt",
        "native.attachment.uploading",
        "Enviando {loaded} bytes",
    ),
    ("conversation", "pt", "native.attachment.ready", "Pronto"),
    (
        "conversation",
        "pt",
        "native.attachment.failed",
        "Falha: {message}",
    ),
    (
        "conversation",
        "pt",
        "native.attachment.cancelled",
        "Cancelado",
    ),
    (
        "workspace",
        "pt",
        "native.navigation",
        "Navegação do espaço de trabalho",
    ),
    (
        "workspace",
        "pt",
        "native.workspacePath",
        "Caminho do espaço de trabalho",
    ),
    (
        "workspace",
        "pt",
        "native.workspacePathPlaceholder",
        "/path/to/workspace",
    ),
];

/// Lookup one overlay row. Missing keys return `None` so the generated oracle
/// catalog and its ordinary fallback chain remain authoritative.
pub fn lookup(namespace: &str, locale: &str, key: &str) -> Option<&'static str> {
    BROWSER_MESSAGES
        .iter()
        .find_map(|(row_namespace, row_locale, row_key, message)| {
            (*row_namespace == namespace && *row_locale == locale && *row_key == key)
                .then_some(*message)
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn overlay_rows_are_complete_for_shipped_locales() {
        let locales = ["en", "zh", "ja", "es", "fr", "de", "ru", "pt"];
        let conversation_keys: std::collections::BTreeSet<_> = super::BROWSER_MESSAGES
            .iter()
            .filter(|row| row.0 == "conversation" && row.1 == "en")
            .map(|row| row.2)
            .collect();
        let workspace_keys: std::collections::BTreeSet<_> = super::BROWSER_MESSAGES
            .iter()
            .filter(|row| row.0 == "workspace" && row.1 == "en")
            .map(|row| row.2)
            .collect();
        for locale in locales {
            for key in &conversation_keys {
                assert!(super::lookup("conversation", locale, key).is_some());
            }
            for key in &workspace_keys {
                assert!(super::lookup("workspace", locale, key).is_some());
            }
        }
    }
}
