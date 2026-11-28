//! Locale identity and platform-neutral message catalog lookup.

use std::collections::HashMap;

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

/// Message catalog. Lookup follows the client contract: the active locale,
/// then English in the requested namespace, then the same chain in `common`.
#[derive(Clone, Debug)]
pub struct MessageCatalog {
    locale: Locale,
    table: HashMap<(&'static str, &'static str, &'static str), &'static str>,
}

/// Clone-local presentation rows absent from the oracle because the neutral
/// Leptos adapter exposes one selection-quote convenience the React composer
/// reaches through message interactions instead. They remain dictionary data:
/// renderers still address them only through typed keys.
const ADAPTER_MESSAGES: &[(&str, &str, &str, &str)] = &[
    (ns::CONVERSATION, "en", "composer.quote", "Quote"),
    (ns::CONVERSATION, "zh", "composer.quote", "引用"),
    (ns::CONVERSATION, "ja", "composer.quote", "引用"),
    (ns::CONVERSATION, "es", "composer.quote", "Citar"),
    (ns::CONVERSATION, "fr", "composer.quote", "Citer"),
    (ns::CONVERSATION, "de", "composer.quote", "Zitieren"),
    (ns::CONVERSATION, "ru", "composer.quote", "Цитировать"),
    (ns::CONVERSATION, "pt", "composer.quote", "Citar"),
];

impl MessageCatalog {
    pub fn new(locale: Locale) -> Self {
        let mut table: HashMap<_, _> = generated::MESSAGES
            .iter()
            .map(|(n, l, k, m)| ((*n, *l, *k), *m))
            .collect();
        table.extend(
            ADAPTER_MESSAGES
                .iter()
                .map(|(n, l, k, m)| ((*n, *l, *k), *m)),
        );
        Self { locale, table }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn lookup_in(&self, namespace: &str, key: &str) -> Option<&'static str> {
        [self.locale, Locale::En]
            .iter()
            .find_map(|locale| self.table.get(&(namespace, locale.code(), key)).copied())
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

fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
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
}

impl PresentationCopy {
    pub const ALL: [Self; 50] = [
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
    fn interpolation_does_not_rescan_substituted_text() {
        assert_eq!(
            interpolate(
                "{a} {missing} {not-word} {}",
                &[("a", "{b}"), ("b", "wrong")]
            ),
            "{b} {missing} {not-word} {}"
        );
    }
}
