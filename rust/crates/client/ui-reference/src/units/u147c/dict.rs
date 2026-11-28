//! `reference` dictionaries for the unified `@` source and inline file
//! navigation, ported verbatim from `packages/client/ui-reference/src/client/locales.ts`.
//!
//! zh is the key-set source of truth; lookups fall back to English, then zh,
//! mirroring the client locale Catalog.

use dsh_ui_prelude::Locale;

/// Dictionary namespace owned by this plugin.
pub const NS: &str = "reference";

/// The reference namespace keys (the zh key set).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    MenuAddToChat,
    MenuAddToChatFailed,
    SectionFiles,
    SectionSubagents,
    SectionSessions,
    CandidateNoCwd,
    CrumbRoot,
    FileOpenTitle,
    FileOpenFailed,
    FileOpenClose,
    FileOpenRetry,
    TimeNow,
    TimeMinutes,
    TimeHours,
    TimeDays,
    TimeMonths,
    TimeYears,
}

impl Key {
    pub const ALL: [Self; 17] = [
        Self::MenuAddToChat,
        Self::MenuAddToChatFailed,
        Self::SectionFiles,
        Self::SectionSubagents,
        Self::SectionSessions,
        Self::CandidateNoCwd,
        Self::CrumbRoot,
        Self::FileOpenTitle,
        Self::FileOpenFailed,
        Self::FileOpenClose,
        Self::FileOpenRetry,
        Self::TimeNow,
        Self::TimeMinutes,
        Self::TimeHours,
        Self::TimeDays,
        Self::TimeMonths,
        Self::TimeYears,
    ];

    /// The dotted dictionary key spelling used in the TypeScript tables.
    pub fn name(self) -> &'static str {
        match self {
            Self::MenuAddToChat => "menu.addToChat",
            Self::MenuAddToChatFailed => "menu.addToChatFailed",
            Self::SectionFiles => "section.files",
            Self::SectionSubagents => "section.subagents",
            Self::SectionSessions => "section.sessions",
            Self::CandidateNoCwd => "candidate.noCwd",
            Self::CrumbRoot => "crumb.root",
            Self::FileOpenTitle => "fileOpen.title",
            Self::FileOpenFailed => "fileOpen.failed",
            Self::FileOpenClose => "fileOpen.close",
            Self::FileOpenRetry => "fileOpen.retry",
            Self::TimeNow => "time.now",
            Self::TimeMinutes => "time.minutes",
            Self::TimeHours => "time.hours",
            Self::TimeDays => "time.days",
            Self::TimeMonths => "time.months",
            Self::TimeYears => "time.years",
        }
    }
}

fn zh(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "添加到对话",
        Key::MenuAddToChatFailed => "无法添加文件，请返回对话后重试",
        Key::SectionFiles => "文件与文件夹",
        Key::SectionSubagents => "子智能体",
        Key::SectionSessions => "对话",
        Key::CandidateNoCwd => "（无工作目录）",
        Key::CrumbRoot => "工作区",
        Key::FileOpenTitle => "无法打开文件",
        Key::FileOpenFailed => "无法打开“{path}”，请重试或关闭此提示",
        Key::FileOpenClose => "关闭",
        Key::FileOpenRetry => "重试",
        Key::TimeNow => "刚刚",
        Key::TimeMinutes => "{n}分钟",
        Key::TimeHours => "{n}小时",
        Key::TimeDays => "{n}天",
        Key::TimeMonths => "{n}个月",
        Key::TimeYears => "{n}年",
    }
}

fn en(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "Add to chat",
        Key::MenuAddToChatFailed => "Couldn’t add file. Return to the chat and try again.",
        Key::SectionFiles => "Files & folders",
        Key::SectionSubagents => "Subagents",
        Key::SectionSessions => "Sessions",
        Key::CandidateNoCwd => "(no cwd)",
        Key::CrumbRoot => "Workspace",
        Key::FileOpenTitle => "Couldn’t open file",
        Key::FileOpenFailed => "Couldn’t open “{path}”. Try again or close this message.",
        Key::FileOpenClose => "Close",
        Key::FileOpenRetry => "Retry",
        Key::TimeNow => "now",
        Key::TimeMinutes => "{n}min",
        Key::TimeHours => "{n}h",
        Key::TimeDays => "{n}d",
        Key::TimeMonths => "{n}mo",
        Key::TimeYears => "{n}y",
    }
}

fn ja(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "チャットに追加",
        Key::MenuAddToChatFailed => {
            "ファイルを追加できませんでした。チャットに戻って再試行してください。"
        }
        Key::SectionFiles => "ファイルとフォルダ",
        Key::SectionSubagents => "サブエージェント",
        Key::SectionSessions => "セッション",
        Key::CandidateNoCwd => "（cwdなし）",
        Key::CrumbRoot => "ワークスペース",
        Key::FileOpenTitle => "ファイルを開けませんでした",
        Key::FileOpenFailed => {
            "「{path}」を開けませんでした。再試行するか、このメッセージを閉じてください。"
        }
        Key::FileOpenClose => "閉じる",
        Key::FileOpenRetry => "再試行",
        Key::TimeNow => "今",
        Key::TimeMinutes => "{n}分",
        Key::TimeHours => "{n}時間",
        Key::TimeDays => "{n}日",
        Key::TimeMonths => "{n}か月",
        Key::TimeYears => "{n}年",
    }
}

fn es(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "Añadir al chat",
        Key::MenuAddToChatFailed => {
            "No se pudo añadir el archivo. Vuelve al chat e inténtalo de nuevo."
        }
        Key::SectionFiles => "Archivos y carpetas",
        Key::SectionSubagents => "Subagentes",
        Key::SectionSessions => "Sesiones",
        Key::CandidateNoCwd => "(sin cwd)",
        Key::CrumbRoot => "Espacio de trabajo",
        Key::FileOpenTitle => "No se pudo abrir el archivo",
        Key::FileOpenFailed => {
            "No se pudo abrir \"{path}\". Inténtalo de nuevo o cierra este mensaje."
        }
        Key::FileOpenClose => "Cerrar",
        Key::FileOpenRetry => "Reintentar",
        Key::TimeNow => "ahora",
        Key::TimeMinutes => "{n}min",
        Key::TimeHours => "{n}h",
        Key::TimeDays => "{n}d",
        Key::TimeMonths => "{n}mo",
        Key::TimeYears => "{n}y",
    }
}

fn fr(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "Ajouter au chat",
        Key::MenuAddToChatFailed => {
            "Impossible d’ajouter le fichier. Revenez au chat et réessayez."
        }
        Key::SectionFiles => "Fichiers et dossiers",
        Key::SectionSubagents => "Sous-agents",
        Key::SectionSessions => "Séances",
        Key::CandidateNoCwd => "(pas de cwd)",
        Key::CrumbRoot => "Espace de travail",
        Key::FileOpenTitle => "Impossible d'ouvrir le fichier",
        Key::FileOpenFailed => "Impossible d'ouvrir \"{path}\". Réessayez ou fermez ce message.",
        Key::FileOpenClose => "Fermer",
        Key::FileOpenRetry => "Réessayer",
        Key::TimeNow => "maintenant",
        Key::TimeMinutes => "{n}min",
        Key::TimeHours => "{n}h",
        Key::TimeDays => "{n}d",
        Key::TimeMonths => "{n}mo",
        Key::TimeYears => "{n}y",
    }
}

fn de(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "Zum Chat hinzufügen",
        Key::MenuAddToChatFailed => {
            "Datei konnte nicht hinzugefügt werden. Kehren Sie zum Chat zurück und versuchen Sie es erneut."
        }
        Key::SectionFiles => "Dateien und Ordner",
        Key::SectionSubagents => "Subagenten",
        Key::SectionSessions => "Sitzungen",
        Key::CandidateNoCwd => "(kein CWD)",
        Key::CrumbRoot => "Arbeitsbereich",
        Key::FileOpenTitle => "Datei konnte nicht geöffnet werden",
        Key::FileOpenFailed => {
            "„{path}“ konnte nicht geöffnet werden. Versuchen Sie es erneut oder schließen Sie diese Nachricht."
        }
        Key::FileOpenClose => "Schließen",
        Key::FileOpenRetry => "Erneut versuchen",
        Key::TimeNow => "jetzt",
        Key::TimeMinutes => "{n}min",
        Key::TimeHours => "{n}h",
        Key::TimeDays => "{n}d",
        Key::TimeMonths => "{n}mo",
        Key::TimeYears => "{n}y",
    }
}

fn ru(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "Добавить в чат",
        Key::MenuAddToChatFailed => {
            "Не удалось добавить файл. Вернитесь в чат и повторите попытку."
        }
        Key::SectionFiles => "Файлы и папки",
        Key::SectionSubagents => "Субагенты",
        Key::SectionSessions => "Сессии",
        Key::CandidateNoCwd => "(без КДВ)",
        Key::CrumbRoot => "Рабочая область",
        Key::FileOpenTitle => "Не удалось открыть файл",
        Key::FileOpenFailed => {
            "Не удалось открыть «{path}». Попробуйте еще раз или закройте это сообщение."
        }
        Key::FileOpenClose => "Закрыть",
        Key::FileOpenRetry => "Повторить",
        Key::TimeNow => "сейчас",
        Key::TimeMinutes => "{n}мин",
        Key::TimeHours => "{n}h",
        Key::TimeDays => "{n}d",
        Key::TimeMonths => "{n}mo",
        Key::TimeYears => "{n}y",
    }
}

fn pt(key: Key) -> &'static str {
    match key {
        Key::MenuAddToChat => "Adicionar ao chat",
        Key::MenuAddToChatFailed => {
            "Não foi possível adicionar o arquivo. Volte ao chat e tente novamente."
        }
        Key::SectionFiles => "Arquivos e pastas",
        Key::SectionSubagents => "Subagentes",
        Key::SectionSessions => "Sessões",
        Key::CandidateNoCwd => "(sem cwd)",
        Key::CrumbRoot => "Espaço de trabalho",
        Key::FileOpenTitle => "Não foi possível abrir o arquivo",
        Key::FileOpenFailed => {
            "Não foi possível abrir “{path}”. Tente novamente ou feche esta mensagem."
        }
        Key::FileOpenClose => "Fechar",
        Key::FileOpenRetry => "Tentar novamente",
        Key::TimeNow => "agora",
        Key::TimeMinutes => "{n}min",
        Key::TimeHours => "{n}h",
        Key::TimeDays => "{n}d",
        Key::TimeMonths => "{n} mês",
        Key::TimeYears => "{n}s",
    }
}

/// Look up one key in one locale, falling back to English, then the zh key set.
pub fn lookup(locale: Locale, key: Key) -> &'static str {
    let message = match locale {
        Locale::Zh => zh(key),
        Locale::En => en(key),
        Locale::Ja => ja(key),
        Locale::Es => es(key),
        Locale::Fr => fr(key),
        Locale::De => de(key),
        Locale::Ru => ru(key),
        Locale::Pt => pt(key),
    };
    // The tables are complete, so this is only the documented fallback shape.
    if message.is_empty() { en(key) } else { message }
}

/// Locale-bound translator matching the plugin's `t` binding.
#[derive(Clone, Copy)]
pub struct Translator {
    locale: Locale,
}

impl Translator {
    pub fn new(locale: Locale) -> Self {
        Self { locale }
    }

    /// Translate one key without parameters.
    pub fn t(&self, key: Key) -> String {
        lookup(self.locale, key).to_string()
    }

    /// Translate one key with its `{name}` placeholders substituted.
    pub fn t_with(&self, key: Key, params: &[(&str, &str)]) -> String {
        let mut message = lookup(self.locale, key).to_string();
        for (name, value) in params {
            message = message.replace(&format!("{{{name}}}"), value);
        }
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_defines_every_key_with_intact_placeholders() {
        for locale in Locale::ALL {
            for key in Key::ALL {
                let message = lookup(locale, key);
                assert!(!message.is_empty(), "{}:{}", locale.code(), key.name());
                let expected = if key.name().starts_with("time.") && key != Key::TimeNow {
                    Some("{n}")
                } else if key == Key::FileOpenFailed {
                    Some("{path}")
                } else {
                    None
                };
                if let Some(placeholder) = expected {
                    assert!(
                        message.contains(placeholder),
                        "{}:{} missing {placeholder}",
                        locale.code(),
                        key.name()
                    );
                }
            }
        }
    }

    #[test]
    fn translator_substitutes_parameters() {
        let t = Translator::new(Locale::En);
        assert_eq!(t.t_with(Key::TimeMinutes, &[("n", "3")]), "3min");
        assert_eq!(t.t(Key::CrumbRoot), "Workspace");
    }
}
