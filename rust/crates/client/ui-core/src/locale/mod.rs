//! Locale identity and platform-neutral message catalog lookup.

use std::collections::HashMap;

pub mod browser;
pub mod dictionaries;
mod generated;
pub mod runtime;

/// Namespaces carried by the generated tables.
pub mod ns {
    pub const COMMON: &str = "common";
    pub const SIDEBAR: &str = "sidebar";
    pub const CONVERSATION: &str = "conversation";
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

/// Message catalog. Lookup follows the client contract: the active locale,
/// then English in the requested namespace, then the same chain in `common`.
#[derive(Clone, Debug)]
pub struct MessageCatalog {
    locale: Locale,
    table: HashMap<(&'static str, &'static str, &'static str), &'static str>,
}

impl MessageCatalog {
    pub fn new(locale: Locale) -> Self {
        let table = generated::MESSAGES
            .iter()
            .map(|(n, l, k, m)| ((*n, *l, *k), *m))
            .collect();
        Self { locale, table }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn lookup_in(&self, namespace: &str, key: &str) -> Option<&'static str> {
        [self.locale, Locale::En].iter().find_map(|locale| {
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
    ComposerSteerQueue,
    Send,
    Queue,
    Steer,
    Stop,
    Copy,
    Copied,
    CodeBlock,
    WrapLines,
    UnwrapLines,
    Footnotes,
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
    pub const fn key(self) -> (&'static str, &'static str) {
        use PresentationCopy::*;
        match self {
            ComposerPlaceholder => (ns::CONVERSATION, "placeholder.hero"),
            ComposerSteerQueue => (ns::CONVERSATION, "placeholder.steerQueue"),
            Send => (ns::CONVERSATION, "input.send"),
            Queue => (ns::CONVERSATION, "input.send.queue"),
            Steer => (ns::CONVERSATION, "input.send.steer"),
            Stop => (ns::CONVERSATION, "input.stop"),
            Copy => (ns::COMMON, "copy"),
            Copied => (ns::COMMON, "copied"),
            CodeBlock => (ns::COMMON, "codeBlock.title"),
            WrapLines => (ns::COMMON, "codeBlock.wrap"),
            UnwrapLines => (ns::COMMON, "codeBlock.unwrap"),
            Footnotes => (ns::COMMON, "markdown.footnotes"),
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
