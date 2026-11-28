//! Plugin metadata locale catalog preserved from `packages/ssh/sandbox-ssh/locale`.
//!
//! The TypeScript package supplies these strings as static package assets for
//! plugin-metadata consumers. They are reproduced verbatim so marketplace and
//! plugin-management surfaces can render the same copy without a TypeScript
//! runtime.

/// Localized plugin metadata for the SSH sandbox package.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SshSandboxLocale {
    /// BCP-47-style language tag used by the TypeScript asset filename.
    pub language: &'static str,
    /// Localized plugin title.
    pub title: &'static str,
    /// Localized plugin description.
    pub description: &'static str,
}

/// English metadata asset (`locale/en.json`).
pub const EN: SshSandboxLocale = SshSandboxLocale {
    language: "en",
    title: "SSH process sandbox",
    description: "Build sandbox commands for remote POSIX processes through the shared SSH helper.",
};

/// German metadata asset (`locale/de.json`).
pub const DE: SshSandboxLocale = SshSandboxLocale {
    language: "de",
    title: "SSH-Prozess-Sandbox",
    description: "Erstellen Sie Sandbox-Befehle für Remote-POSIX-Prozesse über den gemeinsam genutzten SSH-Helfer.",
};

/// Spanish metadata asset (`locale/es.json`).
pub const ES: SshSandboxLocale = SshSandboxLocale {
    language: "es",
    title: "Zona de pruebas de proceso SSH",
    description: "Cree comandos de espacio aislado para procesos POSIX remotos a través del asistente SSH compartido.",
};

/// French metadata asset (`locale/fr.json`).
pub const FR: SshSandboxLocale = SshSandboxLocale {
    language: "fr",
    title: "Bac à sable de processus SSH",
    description: "Créez des commandes sandbox pour les processus POSIX distants via l'assistant SSH partagé.",
};

/// Japanese metadata asset (`locale/ja.json`).
pub const JA: SshSandboxLocale = SshSandboxLocale {
    language: "ja",
    title: "SSH プロセスサンドボックス",
    description: "共通の SSH ヘルパーを通じて、リモートの POSIX プロセス用サンドボックスコマンドを構成します。",
};

/// Portuguese metadata asset (`locale/pt.json`).
pub const PT: SshSandboxLocale = SshSandboxLocale {
    language: "pt",
    title: "Área restrita do processo SSH",
    description: "Crie comandos sandbox para processos POSIX remotos por meio do auxiliar SSH compartilhado.",
};

/// Russian metadata asset (`locale/ru.json`).
pub const RU: SshSandboxLocale = SshSandboxLocale {
    language: "ru",
    title: "Песочница процесса SSH",
    description: "Создавайте команды песочницы для удаленных процессов POSIX с помощью общего помощника SSH.",
};

/// Chinese metadata asset (`locale/zh.json`).
pub const ZH: SshSandboxLocale = SshSandboxLocale {
    language: "zh",
    title: "SSH 进程沙箱",
    description: "通过共享的 SSH 辅助程序，为远程 POSIX 进程构造沙箱命令。",
};

/// Every locale asset shipped by the TypeScript package, in deterministic language order.
pub const ALL: &[SshSandboxLocale] = &[DE, EN, ES, FR, JA, PT, RU, ZH];

/// Look up one exact locale asset by its asset language tag.
pub fn get(language: &str) -> Option<SshSandboxLocale> {
    ALL.iter().copied().find(|entry| entry.language == language)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_preserves_every_source_locale_verbatim() {
        assert_eq!(ALL.len(), 8);
        assert_eq!(get("en").unwrap().title, "SSH process sandbox");
        assert_eq!(get("de").unwrap().title, "SSH-Prozess-Sandbox");
        assert_eq!(get("zh").unwrap().title, "SSH 进程沙箱");
        assert!(get("en-US").is_none());
    }
}
