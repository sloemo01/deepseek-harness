//! Locale identity and platform-neutral message catalog lookup.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::{collections::HashMap, sync::OnceLock};

pub mod browser;
pub mod dictionaries;
mod generated;
pub mod runtime;

/// Namespaces carried by the generated tables.
pub mod ns {
    pub const COMMON: &str = "common";
    pub const SIDEBAR: &str = "sidebar";
    pub const CONVERSATION: &str = "conversation";
    pub const CHAT: &str = "chat";
    pub const WORKSPACE: &str = "workspace";
    pub const TRAJECTORY: &str = "trajectory";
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

    pub fn as_tag(self) -> &'static str {
        self.code()
    }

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

    /// The first supported language from `DSH_LOCALE`, `LC_ALL`, `LC_MESSAGES`, `LANG`; English otherwise.
    pub fn detect() -> Self {
        ["DSH_LOCALE", "LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|v| Self::from_tag(&v))
            .unwrap_or_default()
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

type MessageIndex = HashMap<(&'static str, &'static str, &'static str), &'static str>;

/// Process-wide immutable index over the fixed generated message table. The
/// row count is compile-time bounded, and catalogs share this single index
/// rather than each allocating and cloning a complete copy.
static MESSAGE_INDEX: LazyLock<MessageIndex> = LazyLock::new(|| {
    generated::MESSAGES
        .iter()
        .map(|(n, l, k, m)| ((*n, *l, *k), *m))
        .collect()
});
type MessageTable = HashMap<(&'static str, &'static str, &'static str), &'static str>;

static MESSAGE_TABLE: OnceLock<MessageTable> = OnceLock::new();

fn message_table() -> &'static MessageTable {
    MESSAGE_TABLE.get_or_init(|| {
        let mut table: MessageTable = generated::MESSAGES
            .iter()
            .map(|(n, l, k, m)| ((*n, *l, *k), *m))
            .collect();
        table.extend(
            ADAPTER_MESSAGES
                .iter()
                .map(|(n, l, k, m)| ((*n, *l, *k), *m)),
        );
        table
    })
}

/// Message catalog. Lookup follows the client contract: the active locale,
/// then English in the requested namespace, then the same chain in `common`.
///
/// Memory contract: instances retain only the locale discriminator. All catalogs
/// share one finite immutable generated table initialized at most once, and locale
/// switches never rebuild or clone it.
#[derive(Debug)]
pub struct MessageCatalog {
    locale: Locale,
    table: &'static MessageIndex,
}

/// Clone-local presentation rows absent from the oracle because the neutral
/// Leptos adapter exposes a selection-quote convenience and a simplified event
/// transcript that the React composition reaches through richer interaction
/// nodes. They remain dictionary data: renderers still address them only
/// through typed keys.
const ADAPTER_MESSAGES: &[(&str, &str, &str, &str)] = &[
    (ns::CONVERSATION, "en", "composer.quote", "Quote"),
    (ns::CONVERSATION, "zh", "composer.quote", "引用"),
    (ns::CONVERSATION, "ja", "composer.quote", "引用"),
    (ns::CONVERSATION, "es", "composer.quote", "Citar"),
    (ns::CONVERSATION, "fr", "composer.quote", "Citer"),
    (ns::CONVERSATION, "de", "composer.quote", "Zitieren"),
    (ns::CONVERSATION, "ru", "composer.quote", "Цитировать"),
    (ns::CONVERSATION, "pt", "composer.quote", "Citar"),
    (
        ns::CONVERSATION,
        "en",
        "transcript.toolRunning",
        "Running {name}",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.toolCalling",
        "Calling {name}",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.toolCompleted",
        "Tool completed",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.toolLifecycle",
        "Tool event {event}",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.turnStarted",
        "Turn started",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.turnFinished",
        "Turn finished",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.commandRunning",
        "Running command /{name}",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.commandFinished",
        "Command finished",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.agentError",
        "Agent error",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.toolRunning",
        "正在运行 {name}",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.toolCalling",
        "正在调用 {name}",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.toolCompleted",
        "工具已完成",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.toolLifecycle",
        "工具事件 {event}",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.turnStarted",
        "轮次已开始",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.turnFinished",
        "轮次已完成",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.commandRunning",
        "正在运行命令 /{name}",
    ),
    (
        ns::CONVERSATION,
        "zh",
        "transcript.commandFinished",
        "命令已完成",
    ),
    (ns::CONVERSATION, "zh", "transcript.agentError", "代理错误"),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.toolRunning",
        "{name} を実行中",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.toolCalling",
        "{name} を呼び出し中",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.toolCompleted",
        "ツールが完了しました",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.toolLifecycle",
        "ツールイベント {event}",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.turnStarted",
        "ターンを開始しました",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.turnFinished",
        "ターンが完了しました",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.commandRunning",
        "コマンド /{name} を実行中",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.commandFinished",
        "コマンドが完了しました",
    ),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.agentError",
        "エージェントエラー",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.toolRunning",
        "Ejecutando {name}",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.toolCalling",
        "Llamando a {name}",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.toolCompleted",
        "Herramienta completada",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.toolLifecycle",
        "Evento de herramienta {event}",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.turnStarted",
        "Turno iniciado",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.turnFinished",
        "Turno finalizado",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.commandRunning",
        "Ejecutando comando /{name}",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.commandFinished",
        "Comando finalizado",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.agentError",
        "Error del agente",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.toolRunning",
        "Exécution de {name}",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.toolCalling",
        "Appel de {name}",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.toolCompleted",
        "Outil terminé",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.toolLifecycle",
        "Événement d’outil {event}",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.turnStarted",
        "Tour démarré",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.turnFinished",
        "Tour terminé",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.commandRunning",
        "Exécution de la commande /{name}",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.commandFinished",
        "Commande terminée",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.agentError",
        "Erreur de l’agent",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.toolRunning",
        "{name} wird ausgeführt",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.toolCalling",
        "{name} wird aufgerufen",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.toolCompleted",
        "Werkzeug abgeschlossen",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.toolLifecycle",
        "Werkzeugereignis {event}",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.turnStarted",
        "Runde gestartet",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.turnFinished",
        "Runde abgeschlossen",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.commandRunning",
        "Befehl /{name} wird ausgeführt",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.commandFinished",
        "Befehl abgeschlossen",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.agentError",
        "Agentenfehler",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.toolRunning",
        "Выполняется {name}",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.toolCalling",
        "Вызывается {name}",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.toolCompleted",
        "Инструмент завершён",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.toolLifecycle",
        "Событие инструмента {event}",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.turnStarted",
        "Ход начат",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.turnFinished",
        "Ход завершён",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.commandRunning",
        "Выполняется команда /{name}",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.commandFinished",
        "Команда завершена",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.agentError",
        "Ошибка агента",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.toolRunning",
        "Executando {name}",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.toolCalling",
        "Chamando {name}",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.toolCompleted",
        "Ferramenta concluída",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.toolLifecycle",
        "Evento de ferramenta {event}",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.turnStarted",
        "Turno iniciado",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.turnFinished",
        "Turno concluído",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.commandRunning",
        "Executando comando /{name}",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.commandFinished",
        "Comando concluído",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.agentError",
        "Erro do agente",
    ),
    (ns::CONVERSATION, "en", "transcript.role.user", "User"),
    (
        ns::CONVERSATION,
        "en",
        "transcript.role.assistant",
        "Assistant",
    ),
    (
        ns::CONVERSATION,
        "en",
        "transcript.role.reasoning",
        "Reasoning",
    ),
    (ns::CONVERSATION, "en", "transcript.role.process", "Process"),
    (ns::CONVERSATION, "en", "transcript.role.notice", "Notice"),
    (ns::CONVERSATION, "en", "transcript.role.error", "Error"),
    (ns::CONVERSATION, "zh", "transcript.role.user", "用户"),
    (ns::CONVERSATION, "zh", "transcript.role.assistant", "助手"),
    (ns::CONVERSATION, "zh", "transcript.role.reasoning", "推理"),
    (ns::CONVERSATION, "zh", "transcript.role.process", "过程"),
    (ns::CONVERSATION, "zh", "transcript.role.notice", "通知"),
    (ns::CONVERSATION, "zh", "transcript.role.error", "错误"),
    (ns::CONVERSATION, "ja", "transcript.role.user", "ユーザー"),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.role.assistant",
        "アシスタント",
    ),
    (ns::CONVERSATION, "ja", "transcript.role.reasoning", "推論"),
    (
        ns::CONVERSATION,
        "ja",
        "transcript.role.process",
        "プロセス",
    ),
    (ns::CONVERSATION, "ja", "transcript.role.notice", "通知"),
    (ns::CONVERSATION, "ja", "transcript.role.error", "エラー"),
    (ns::CONVERSATION, "es", "transcript.role.user", "Usuario"),
    (
        ns::CONVERSATION,
        "es",
        "transcript.role.assistant",
        "Asistente",
    ),
    (
        ns::CONVERSATION,
        "es",
        "transcript.role.reasoning",
        "Razonamiento",
    ),
    (ns::CONVERSATION, "es", "transcript.role.process", "Proceso"),
    (ns::CONVERSATION, "es", "transcript.role.notice", "Aviso"),
    (ns::CONVERSATION, "es", "transcript.role.error", "Error"),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.role.user",
        "Utilisateur",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.role.assistant",
        "Assistant",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.role.reasoning",
        "Raisonnement",
    ),
    (
        ns::CONVERSATION,
        "fr",
        "transcript.role.process",
        "Processus",
    ),
    (ns::CONVERSATION, "fr", "transcript.role.notice", "Avis"),
    (ns::CONVERSATION, "fr", "transcript.role.error", "Erreur"),
    (ns::CONVERSATION, "de", "transcript.role.user", "Benutzer"),
    (
        ns::CONVERSATION,
        "de",
        "transcript.role.assistant",
        "Assistent",
    ),
    (
        ns::CONVERSATION,
        "de",
        "transcript.role.reasoning",
        "Reasoning",
    ),
    (ns::CONVERSATION, "de", "transcript.role.process", "Prozess"),
    (ns::CONVERSATION, "de", "transcript.role.notice", "Hinweis"),
    (ns::CONVERSATION, "de", "transcript.role.error", "Fehler"),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.role.user",
        "Пользователь",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.role.assistant",
        "Ассистент",
    ),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.role.reasoning",
        "Рассуждение",
    ),
    (ns::CONVERSATION, "ru", "transcript.role.process", "Процесс"),
    (
        ns::CONVERSATION,
        "ru",
        "transcript.role.notice",
        "Уведомление",
    ),
    (ns::CONVERSATION, "ru", "transcript.role.error", "Ошибка"),
    (ns::CONVERSATION, "pt", "transcript.role.user", "Usuário"),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.role.assistant",
        "Assistente",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.role.reasoning",
        "Raciocínio",
    ),
    (
        ns::CONVERSATION,
        "pt",
        "transcript.role.process",
        "Processo",
    ),
    (ns::CONVERSATION, "pt", "transcript.role.notice", "Aviso"),
    (ns::CONVERSATION, "pt", "transcript.role.error", "Erro"),
];

impl MessageCatalog {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            table: &MESSAGE_INDEX,
        }
        Self { locale }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn lookup_in(&self, namespace: &str, key: &str) -> Option<&'static str> {
        [self.locale, Locale::En].iter().find_map(|locale| {
            message_table()
                .get(&(namespace, locale.code(), key))
                .copied()
            browser::lookup(namespace, locale.code(), key)
                .or_else(|| self.table.get(&(namespace, locale.code(), key)).copied())
        })
    }

    pub fn lookup(&self, namespace: &str, key: &str) -> Option<&'static str> {
        self.lookup_in(namespace, key).or_else(|| {
            (namespace != ns::COMMON)
                .then(|| self.lookup_in(ns::COMMON, key))
                .flatten()
        })
    }

    /// Translate; exactly like the client locale runtime, a missing key renders
    /// as the key itself without its namespace.
    pub fn text(&self, namespace: &str, key: &str) -> String {
        self.lookup(namespace, key).unwrap_or(key).to_owned()
    }

    /// Translate and substitute `{name}` placeholders in one left-to-right
    /// pass. Names are ASCII word characters, unknown placeholders remain
    /// verbatim, and substituted text is never rescanned.
    pub fn text_with(&self, namespace: &str, key: &str, args: &[(&str, &str)]) -> String {
        interpolate(&self.text(namespace, key), args)
    }

    /// Registered runtime namespaces embedded from the client oracle.
    pub fn namespaces(&self) -> &'static [&'static str] {
        generated::NAMESPACES
    }
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Interpolate `{name}` placeholders using the client locale runtime semantics.
/// Substitution is single-pass and substituted text is never rescanned.
pub fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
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

/// Composer chrome and Markdown actions shared by presentation components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentationCopy {
    ComposerPlaceholder,
    ComposerPlaceholderDefault,
    ComposerSteerQueue,
    ComposerCommands,
    ComposerFile,
    AttachmentPending,
    AttachmentRemove,
    AttachmentRetry,
    AttachmentUploading,
    AttachmentUploadFailed,
    AttachmentReady,
    AttachmentCancelled,
    ComposerQuote,
    Send,
    Queue,
    Steer,
    Stop,
    Retry,
    Copy,
    Copied,
    CodeBlock,
    WrapLines,
    UnwrapLines,
    Footnotes,
    Loading,
    ChatView,
    ChatLoadOlder,
    TranscriptRunning,
    ProcessStepCountOne,
    ProcessStepCountOther,
    TranscriptToolRunning,
    TranscriptToolCalling,
    TranscriptToolCompleted,
    TranscriptToolLifecycle,
    TranscriptTurnStarted,
    TranscriptTurnFinished,
    TranscriptCommandRunning,
    TranscriptCommandFinished,
    TranscriptAgentError,
    TranscriptAttachments,
    ListSeparator,
    TranscriptRoleUser,
    TranscriptRoleAssistant,
    TranscriptRoleReasoning,
    TranscriptRoleProcess,
    TranscriptRoleNotice,
    TranscriptRoleError,
    WorkspaceSectionWorkspaces,
    WorkspaceSectionSessions,
    WorkspaceAdd,
    WorkspaceRename,
    WorkspaceRenameTitle,
    SessionRenameTitle,
    SessionNew,
    SessionNewAction,
    SessionArchive,
    SessionUnarchive,
    SessionPin,
    SessionUnpin,
    SessionArchiveTitle,
    SessionUnarchiveTitle,
    SessionPinTitle,
    SessionUnpinTitle,
    SessionStatusRunning,
    SessionStatusIdle,
    SessionRowPinned,
    SessionRowArchived,
    Cancel,
    InputCommands,
    InputFile,
    ShortcutNewline,
    ComposerRegion,
    ComposerHostCommandClaim,
    ComposerReferences,
    ComposerMessage,
    ComposerQuote,
    ComposerHint,
    TranscriptLabel,
    ShowEarlier,
    EmptyTranscript,
    RoleUser,
    RoleAssistant,
    RoleReasoning,
    RoleProcess,
    RoleNotice,
    RoleError,
    AttachmentRetry,
    AttachmentRemove,
    AttachmentReading,
    AttachmentUploading,
    AttachmentReady,
    AttachmentFailed,
    AttachmentCancelled,
    WorkspaceNavigation,
    WorkspacePath,
    WorkspacePathPlaceholder,
    SectionWorkspaces,
    SectionSessions,
    WorkspaceAdd,
    ActionsNewSession,
    Rename,
    RenameWorkspaceTitle,
    RenameSessionTitle,
    ActionsArchive,
    ActionsUnarchive,
    ActionsPin,
    ActionsUnpin,
    StatusRunning,
    StatusIdle,
    SessionNew,
    RowArchived,
    RowPinned,
    ChatLoadOlder,
    ResizeSidebar,
    ResizeRightbar,
}

impl PresentationCopy {
    pub const ALL: [Self; 67] = [
        Self::ComposerPlaceholder,
        Self::ComposerPlaceholderDefault,
        Self::ComposerSteerQueue,
        Self::ComposerCommands,
        Self::ComposerFile,
        Self::AttachmentPending,
        Self::AttachmentRemove,
        Self::AttachmentRetry,
        Self::AttachmentUploading,
        Self::AttachmentUploadFailed,
        Self::AttachmentReady,
        Self::AttachmentCancelled,
        Self::ComposerQuote,
        Self::Send,
        Self::Queue,
        Self::Steer,
        Self::Stop,
        Self::Retry,
        Self::Copy,
        Self::Copied,
        Self::CodeBlock,
        Self::WrapLines,
        Self::UnwrapLines,
        Self::Footnotes,
        Self::Loading,
        Self::ChatView,
        Self::ChatLoadOlder,
        Self::TranscriptRunning,
        Self::ProcessStepCountOne,
        Self::ProcessStepCountOther,
        Self::TranscriptToolRunning,
        Self::TranscriptToolCalling,
        Self::TranscriptToolCompleted,
        Self::TranscriptToolLifecycle,
        Self::TranscriptTurnStarted,
        Self::TranscriptTurnFinished,
        Self::TranscriptCommandRunning,
        Self::TranscriptCommandFinished,
        Self::TranscriptAgentError,
        Self::TranscriptAttachments,
        Self::ListSeparator,
        Self::TranscriptRoleUser,
        Self::TranscriptRoleAssistant,
        Self::TranscriptRoleReasoning,
        Self::TranscriptRoleProcess,
        Self::TranscriptRoleNotice,
        Self::TranscriptRoleError,
        Self::WorkspaceSectionWorkspaces,
        Self::WorkspaceSectionSessions,
        Self::WorkspaceAdd,
        Self::WorkspaceRename,
        Self::WorkspaceRenameTitle,
        Self::SessionRenameTitle,
        Self::SessionNew,
        Self::SessionNewAction,
        Self::SessionArchive,
        Self::SessionUnarchive,
        Self::SessionPin,
        Self::SessionUnpin,
        Self::SessionArchiveTitle,
        Self::SessionUnarchiveTitle,
        Self::SessionPinTitle,
        Self::SessionUnpinTitle,
        Self::SessionStatusRunning,
        Self::SessionStatusIdle,
        Self::SessionRowPinned,
        Self::SessionRowArchived,
    ];

    pub const fn key(self) -> (&'static str, &'static str) {
        use PresentationCopy::*;
        match self {
            ComposerPlaceholder => (ns::CONVERSATION, "placeholder.hero"),
            ComposerPlaceholderDefault => (ns::CONVERSATION, "placeholder.default"),
            ComposerSteerQueue => (ns::CONVERSATION, "placeholder.steerQueue"),
            ComposerCommands => (ns::CONVERSATION, "input.commands"),
            ComposerFile => (ns::CONVERSATION, "input.file"),
            AttachmentPending => (ns::CONVERSATION, "attachment.pending"),
            AttachmentRemove => (ns::CONVERSATION, "file.remove"),
            AttachmentRetry => (ns::CONVERSATION, "file.retry"),
            AttachmentUploading => (ns::CONVERSATION, "file.uploading"),
            AttachmentUploadFailed => (ns::CONVERSATION, "file.uploadFailed"),
            AttachmentReady => (ns::CONVERSATION, "detail.status.ready"),
            AttachmentCancelled => (ns::CONVERSATION, "detail.status.killed"),
            ComposerQuote => (ns::CONVERSATION, "composer.quote"),
            Send => (ns::CONVERSATION, "input.send"),
            Queue => (ns::CONVERSATION, "input.send.queue"),
            Steer => (ns::CONVERSATION, "input.send.steer"),
            Stop => (ns::CONVERSATION, "input.stop"),
            Retry => (ns::COMMON, "retry"),
            Copy => (ns::COMMON, "copy"),
            Copied => (ns::COMMON, "copied"),
            CodeBlock => (ns::COMMON, "codeBlock.title"),
            WrapLines => (ns::COMMON, "codeBlock.wrap"),
            UnwrapLines => (ns::COMMON, "codeBlock.unwrap"),
            Footnotes => (ns::COMMON, "markdown.footnotes"),
            Loading => (ns::COMMON, "loading"),
            ChatView => (ns::CHAT, "view.chat"),
            ChatLoadOlder => (ns::CHAT, "chat.loadOlder"),
            TranscriptRunning => (ns::CHAT, "row.running"),
            ProcessStepCountOne => (ns::TRAJECTORY, "summary.steps.one"),
            ProcessStepCountOther => (ns::TRAJECTORY, "summary.steps.other"),
            TranscriptToolRunning => (ns::CONVERSATION, "transcript.toolRunning"),
            TranscriptToolCalling => (ns::CONVERSATION, "transcript.toolCalling"),
            TranscriptToolCompleted => (ns::CONVERSATION, "transcript.toolCompleted"),
            TranscriptToolLifecycle => (ns::CONVERSATION, "transcript.toolLifecycle"),
            TranscriptTurnStarted => (ns::CONVERSATION, "transcript.turnStarted"),
            TranscriptTurnFinished => (ns::CONVERSATION, "transcript.turnFinished"),
            TranscriptCommandRunning => (ns::CONVERSATION, "transcript.commandRunning"),
            TranscriptCommandFinished => (ns::CONVERSATION, "transcript.commandFinished"),
            TranscriptAgentError => (ns::CONVERSATION, "transcript.agentError"),
            TranscriptAttachments => (ns::TRAJECTORY, "layout.fileAttachments"),
            ListSeparator => (ns::CHAT, "message.turnProcess.separator"),
            TranscriptRoleUser => (ns::CONVERSATION, "transcript.role.user"),
            TranscriptRoleAssistant => (ns::CONVERSATION, "transcript.role.assistant"),
            TranscriptRoleReasoning => (ns::CONVERSATION, "transcript.role.reasoning"),
            TranscriptRoleProcess => (ns::CONVERSATION, "transcript.role.process"),
            TranscriptRoleNotice => (ns::CONVERSATION, "transcript.role.notice"),
            TranscriptRoleError => (ns::CONVERSATION, "transcript.role.error"),
            WorkspaceSectionWorkspaces => (ns::WORKSPACE, "section.workspaces"),
            WorkspaceSectionSessions => (ns::WORKSPACE, "section.sessions"),
            WorkspaceAdd => (ns::WORKSPACE, "workspace.add"),
            WorkspaceRename => (ns::WORKSPACE, "rename"),
            WorkspaceRenameTitle => (ns::WORKSPACE, "rename.workspace.title"),
            SessionRenameTitle => (ns::WORKSPACE, "rename.session.title"),
            SessionNew => (ns::WORKSPACE, "session.new"),
            SessionNewAction => (ns::WORKSPACE, "actions.newSession"),
            SessionArchive => (ns::WORKSPACE, "actions.archive"),
            SessionUnarchive => (ns::WORKSPACE, "actions.unarchive"),
            SessionPin => (ns::WORKSPACE, "actions.pin"),
            SessionUnpin => (ns::WORKSPACE, "actions.unpin"),
            SessionArchiveTitle => (ns::WORKSPACE, "menu.archiveSession"),
            SessionUnarchiveTitle => (ns::WORKSPACE, "menu.unarchiveSession"),
            SessionPinTitle => (ns::WORKSPACE, "menu.pinSession"),
            SessionUnpinTitle => (ns::WORKSPACE, "menu.unpinSession"),
            SessionStatusRunning => (ns::WORKSPACE, "status.running"),
            SessionStatusIdle => (ns::WORKSPACE, "status.idle"),
            SessionRowPinned => (ns::WORKSPACE, "row.pinned"),
            SessionRowArchived => (ns::WORKSPACE, "row.archived"),
            Cancel => (ns::COMMON, "cancel"),
            InputCommands => (ns::CONVERSATION, "input.commands"),
            InputFile => (ns::CONVERSATION, "input.file"),
            ShortcutNewline => (ns::CONVERSATION, "shortcut.newline"),
            ComposerRegion => (ns::CONVERSATION, "native.composer.region"),
            ComposerHostCommandClaim => (ns::CONVERSATION, "native.composer.hostCommandClaim"),
            ComposerReferences => (ns::CONVERSATION, "native.composer.references"),
            ComposerMessage => (ns::CONVERSATION, "native.composer.message"),
            ComposerQuote => (ns::CONVERSATION, "native.composer.quote"),
            ComposerHint => (ns::CONVERSATION, "native.composer.hint"),
            TranscriptLabel => (ns::CONVERSATION, "native.transcript"),
            ShowEarlier => (ns::CONVERSATION, "native.showEarlier"),
            EmptyTranscript => (ns::CONVERSATION, "native.emptyTranscript"),
            RoleUser => (ns::CONVERSATION, "native.role.user"),
            RoleAssistant => (ns::CONVERSATION, "native.role.assistant"),
            RoleReasoning => (ns::CONVERSATION, "native.role.reasoning"),
            RoleProcess => (ns::CONVERSATION, "native.role.process"),
            RoleNotice => (ns::CONVERSATION, "native.role.notice"),
            RoleError => (ns::CONVERSATION, "native.role.error"),
            AttachmentRetry => (ns::CONVERSATION, "file.retry"),
            AttachmentRemove => (ns::CONVERSATION, "file.remove"),
            AttachmentReading => (ns::CONVERSATION, "native.attachment.reading"),
            AttachmentUploading => (ns::CONVERSATION, "native.attachment.uploading"),
            AttachmentReady => (ns::CONVERSATION, "native.attachment.ready"),
            AttachmentFailed => (ns::CONVERSATION, "native.attachment.failed"),
            AttachmentCancelled => (ns::CONVERSATION, "native.attachment.cancelled"),
            WorkspaceNavigation => ("workspace", "native.navigation"),
            WorkspacePath => ("workspace", "native.workspacePath"),
            WorkspacePathPlaceholder => ("workspace", "native.workspacePathPlaceholder"),
            SectionWorkspaces => ("workspace", "section.workspaces"),
            SectionSessions => ("workspace", "section.sessions"),
            WorkspaceAdd => ("workspace", "workspace.add"),
            ActionsNewSession => ("workspace", "actions.newSession"),
            Rename => ("workspace", "rename"),
            RenameWorkspaceTitle => ("workspace", "rename.workspace.title"),
            RenameSessionTitle => ("workspace", "rename.session.title"),
            ActionsArchive => ("workspace", "actions.archive"),
            ActionsUnarchive => ("workspace", "actions.unarchive"),
            ActionsPin => ("workspace", "actions.pin"),
            ActionsUnpin => ("workspace", "actions.unpin"),
            StatusRunning => ("workspace", "status.running"),
            StatusIdle => ("workspace", "status.idle"),
            SessionNew => ("workspace", "session.new"),
            RowArchived => ("workspace", "row.archived"),
            RowPinned => ("workspace", "row.pinned"),
            ChatLoadOlder => ("chat", "chat.loadOlder"),
            ResizeSidebar => ("shell", "native.resizeSidebar"),
            ResizeRightbar => ("shell", "native.resizeRightbar"),
        }
    }

    pub fn resolve(self, catalog: &MessageCatalog) -> String {
        let (namespace, key) = self.key();
        catalog.text(namespace, key)
    }

    pub fn resolve_with(self, catalog: &MessageCatalog, args: &[(&str, &str)]) -> String {
        let (namespace, key) = self.key();
        catalog.text_with(namespace, key, args)
    }
}

/// Upper bound for one materialized browser-chrome copy set. The struct has a
/// fixed field count, contains no transcript/workspace/user content, and is
/// replaced atomically when locale changes rather than accumulated.
pub const BROWSER_CHROME_COPY_BYTE_BUDGET: usize = 8192;

/// Fixed browser chrome strings consumed by Leptos/GPUI presentation adapters.
///
/// Materializing this small struct at the composition root avoids cloning the
/// full generated catalog into every component. Templates keep their `{name}`
/// placeholders and are expanded at the render edge with [`interpolate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserChromeCopy {
    pub composer_region: String,
    pub composer_host_command_claim: String,
    pub composer_references: String,
    pub composer_message: String,
    pub composer_placeholder: String,
    pub composer_quote: String,
    pub composer_hint: String,
    pub attach: String,
    pub send: String,
    pub stop: String,
    pub cancel: String,
    pub retry_upload: String,
    pub remove_file: String,
    pub attachment_reading: String,
    pub attachment_uploading: String,
    pub attachment_ready: String,
    pub attachment_failed: String,
    pub attachment_cancelled: String,
    pub workspace_navigation: String,
    pub workspaces: String,
    pub workspace_path: String,
    pub workspace_path_placeholder: String,
    pub add_workspace: String,
    pub sessions: String,
    pub new_session: String,
    pub session_new: String,
    pub rename: String,
    pub rename_workspace_title: String,
    pub rename_session_title: String,
    pub archive: String,
    pub unarchive: String,
    pub pin: String,
    pub unpin: String,
    pub status_running: String,
    pub status_idle: String,
    pub row_archived: String,
    pub row_pinned: String,
    pub transcript_label: String,
    pub load_older: String,
    pub show_earlier: String,
    pub empty_transcript: String,
    pub role_user: String,
    pub role_assistant: String,
    pub role_reasoning: String,
    pub role_process: String,
    pub role_notice: String,
    pub role_error: String,
    pub resize_sidebar: String,
    pub resize_rightbar: String,
}

impl BrowserChromeCopy {
    /// Resolve every fixed chrome string for the catalog's active locale.
    pub fn resolve(catalog: &MessageCatalog) -> Self {
        use PresentationCopy::*;
        let resolve = |key: PresentationCopy| key.resolve(catalog);
        Self {
            composer_region: resolve(ComposerRegion),
            composer_host_command_claim: resolve(ComposerHostCommandClaim),
            composer_references: resolve(ComposerReferences),
            composer_message: resolve(ComposerMessage),
            composer_placeholder: resolve(ComposerPlaceholder),
            composer_quote: resolve(ComposerQuote),
            composer_hint: resolve(ComposerHint),
            attach: resolve(InputFile),
            send: resolve(Send),
            stop: resolve(Stop),
            cancel: resolve(Cancel),
            retry_upload: resolve(AttachmentRetry),
            remove_file: resolve(AttachmentRemove),
            attachment_reading: resolve(AttachmentReading),
            attachment_uploading: resolve(AttachmentUploading),
            attachment_ready: resolve(AttachmentReady),
            attachment_failed: resolve(AttachmentFailed),
            attachment_cancelled: resolve(AttachmentCancelled),
            workspace_navigation: resolve(WorkspaceNavigation),
            workspaces: resolve(SectionWorkspaces),
            workspace_path: resolve(WorkspacePath),
            workspace_path_placeholder: resolve(WorkspacePathPlaceholder),
            add_workspace: resolve(WorkspaceAdd),
            sessions: resolve(SectionSessions),
            new_session: resolve(ActionsNewSession),
            session_new: resolve(SessionNew),
            rename: resolve(Rename),
            rename_workspace_title: resolve(RenameWorkspaceTitle),
            rename_session_title: resolve(RenameSessionTitle),
            archive: resolve(ActionsArchive),
            unarchive: resolve(ActionsUnarchive),
            pin: resolve(ActionsPin),
            unpin: resolve(ActionsUnpin),
            status_running: resolve(StatusRunning),
            status_idle: resolve(StatusIdle),
            row_archived: resolve(RowArchived),
            row_pinned: resolve(RowPinned),
            transcript_label: resolve(TranscriptLabel),
            load_older: resolve(ChatLoadOlder),
            show_earlier: resolve(ShowEarlier),
            empty_transcript: resolve(EmptyTranscript),
            role_user: resolve(RoleUser),
            role_assistant: resolve(RoleAssistant),
            role_reasoning: resolve(RoleReasoning),
            role_process: resolve(RoleProcess),
            role_notice: resolve(RoleNotice),
            role_error: resolve(RoleError),
            resize_sidebar: resolve(ResizeSidebar),
            resize_rightbar: resolve(ResizeRightbar),
        }
    }

    /// Bytes retained by the owned strings, excluding fixed struct metadata.
    pub fn retained_bytes(&self) -> usize {
        [
            &self.composer_region,
            &self.composer_host_command_claim,
            &self.composer_references,
            &self.composer_message,
            &self.composer_placeholder,
            &self.composer_quote,
            &self.composer_hint,
            &self.attach,
            &self.send,
            &self.stop,
            &self.cancel,
            &self.retry_upload,
            &self.remove_file,
            &self.attachment_reading,
            &self.attachment_uploading,
            &self.attachment_ready,
            &self.attachment_failed,
            &self.attachment_cancelled,
            &self.workspace_navigation,
            &self.workspaces,
            &self.workspace_path,
            &self.workspace_path_placeholder,
            &self.add_workspace,
            &self.sessions,
            &self.new_session,
            &self.session_new,
            &self.rename,
            &self.rename_workspace_title,
            &self.rename_session_title,
            &self.archive,
            &self.unarchive,
            &self.pin,
            &self.unpin,
            &self.status_running,
            &self.status_idle,
            &self.row_archived,
            &self.row_pinned,
            &self.transcript_label,
            &self.load_older,
            &self.show_earlier,
            &self.empty_transcript,
            &self.role_user,
            &self.role_assistant,
            &self.role_reasoning,
            &self.role_process,
            &self.role_notice,
            &self.role_error,
            &self.resize_sidebar,
            &self.resize_rightbar,
        ]
        .iter()
        .map(|value| value.len())
        .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_falls_back_through_english_and_common() {
        let mut catalog = MessageCatalog::new(Locale::En);
        assert_eq!(catalog.lookup("common", "copy"), Some("Copy"));
        catalog.set_locale(Locale::Zh);
        assert_eq!(catalog.lookup("common", "copy"), Some("复制"));
        assert_eq!(catalog.lookup("conversation", "copy"), Some("复制"));
        assert_eq!(catalog.text("sidebar", "missing"), "missing");
    }

    #[test]
    fn catalogs_share_the_bounded_message_index() {
        let first = MessageCatalog::new(Locale::En);
        let second = first.clone();
        let third = MessageCatalog::new(Locale::Zh);
        assert!(std::ptr::eq(first.table, second.table));
        assert!(std::ptr::eq(first.table, third.table));
        assert_eq!(first.table.len(), generated::MESSAGES.len());
    fn every_presentation_key_resolves_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = MessageCatalog::new(locale);
            for copy in PresentationCopy::ALL {
                let (namespace, key) = copy.key();
                assert!(
                    catalog.lookup(namespace, key).is_some(),
                    "{locale:?} missing {namespace}/{key}"
                );
            }
        }
    }

    #[test]
    fn adapter_rows_are_complete_for_every_shipped_locale() {
        let keys = ADAPTER_MESSAGES
            .iter()
            .map(|(_, _, key, _)| *key)
            .collect::<std::collections::BTreeSet<_>>();
        for locale in Locale::ALL {
            for key in keys.iter().copied() {
                assert!(
                    message_table().contains_key(&(ns::CONVERSATION, locale.code(), key)),
                    "{} missing adapter row {key}",
                    locale.code()
                );
            }
        }
    }

    #[test]
    fn catalog_rows_are_one_fixed_generated_table() {
        let catalog = MessageCatalog::new(Locale::En);
        assert_eq!(
            message_table().len(),
            generated::MESSAGES.len() + ADAPTER_MESSAGES.len()
        );
        assert_eq!(
            PresentationCopy::TranscriptAttachments.resolve_with(&catalog, &[("count", "3")]),
            "Files ×3"
        );
    }

    #[test]
    fn locale_switching_never_rebuilds_or_grows_the_shared_table() {
        let mut catalog = MessageCatalog::new(Locale::En);
        let table = message_table();
        let before = (table as *const MessageTable, table.len(), table.capacity());
        for locale in Locale::ALL {
            catalog.set_locale(locale);
            let current = message_table();
            assert_eq!(
                (
                    current as *const MessageTable,
                    current.len(),
                    current.capacity()
                ),
                before
            );
        }
        assert_eq!(
            std::mem::size_of::<MessageCatalog>(),
            std::mem::size_of::<Locale>()
        );
    }

    #[test]
    fn interpolation_does_not_rescan_substituted_text() {
        assert_eq!(
            interpolate(
                "{a} {missing} {not-word} {}",
                &[("a", "{b}"), ("b", "wrong")]
            ),
            "{b} {missing} {not-word} {}"
        );
    }

    #[test]
    fn browser_chrome_copy_is_typed_localized_and_bounded() {
        let english = MessageCatalog::new(Locale::En);
        let copy = BrowserChromeCopy::resolve(&english);
        assert_eq!(copy.send, "Send message");
        assert_eq!(copy.composer_region, "Composer");
        assert_eq!(copy.rename_session_title, "Rename session");
        assert!(copy.retained_bytes() < BROWSER_CHROME_COPY_BYTE_BUDGET);

        let zh = MessageCatalog::new(Locale::Zh);
        let localized = BrowserChromeCopy::resolve(&zh);
        assert_eq!(localized.composer_region, "消息编辑器");
        assert_eq!(localized.rename_session_title, "重命名会话");
        assert!(localized.retained_bytes() < BROWSER_CHROME_COPY_BYTE_BUDGET);
        assert_ne!(localized.show_earlier, copy.show_earlier);
    }
}
