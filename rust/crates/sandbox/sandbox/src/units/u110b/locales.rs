//! Locale-owned sandbox approval text; audit inputs remain verbatim.

use serde::{Deserialize, Serialize};

/// English escalation message.
pub fn en_escalation(mode: &str, justification: &str) -> String {
    format!("Allow this operation with {mode} permissions: {justification}")
}

/// Chinese escalation message.
pub fn zh_escalation(mode: &str, justification: &str) -> String {
    format!("允许本次操作使用 {mode} 权限：{justification}")
}

/// Japanese escalation message.
pub fn ja_escalation(mode: &str, justification: &str) -> String {
    format!("{mode} 権限でこの操作を許可します：{justification}")
}

/// Spanish escalation message.
pub fn es_escalation(mode: &str, justification: &str) -> String {
    format!("Permitir esta operación con permisos {mode}: {justification}")
}

/// French escalation message.
pub fn fr_escalation(mode: &str, justification: &str) -> String {
    format!("Autoriser cette opération avec les permissions {mode} : {justification}")
}

/// German escalation message.
pub fn de_escalation(mode: &str, justification: &str) -> String {
    format!("Diesen Vorgang mit {mode}-Berechtigungen zulassen: {justification}")
}

/// Russian escalation message.
pub fn ru_escalation(mode: &str, justification: &str) -> String {
    format!("Разрешить эту операцию с правами {mode}: {justification}")
}

/// Portuguese escalation message.
pub fn pt_escalation(mode: &str, justification: &str) -> String {
    format!("Permitir esta operação com permissões {mode}: {justification}")
}

/** One locale dictionary, mirroring the exported TypeScript locale objects. */
#[derive(Debug, Clone, Copy)]
pub struct SandboxLocaleMessages {
    pub escalation: fn(&str, &str) -> String,
}

#[allow(non_upper_case_globals)]
pub static en: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: en_escalation,
};
#[allow(non_upper_case_globals)]
pub static zh: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: zh_escalation,
};
#[allow(non_upper_case_globals)]
pub static ja: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: ja_escalation,
};
#[allow(non_upper_case_globals)]
pub static es: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: es_escalation,
};
#[allow(non_upper_case_globals)]
pub static fr: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: fr_escalation,
};
#[allow(non_upper_case_globals)]
pub static de: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: de_escalation,
};
#[allow(non_upper_case_globals)]
pub static ru: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: ru_escalation,
};
#[allow(non_upper_case_globals)]
pub static pt: SandboxLocaleMessages = SandboxLocaleMessages {
    escalation: pt_escalation,
};

/// The closed locale set carried by a localized approval-display reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxLocale {
    En,
    Zh,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

/// Localized approval text with the exact eight locales populated by the TypeScript object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalizedText {
    pub en: String,
    pub zh: String,
    pub ja: String,
    pub es: String,
    pub fr: String,
    pub de: String,
    pub ru: String,
    pub pt: String,
}

impl LocalizedText {
    /// Borrow one locale's exact text.
    pub fn get(&self, locale: SandboxLocale) -> &str {
        match locale {
            SandboxLocale::En => &self.en,
            SandboxLocale::Zh => &self.zh,
            SandboxLocale::Ja => &self.ja,
            SandboxLocale::Es => &self.es,
            SandboxLocale::Fr => &self.fr,
            SandboxLocale::De => &self.de,
            SandboxLocale::Ru => &self.ru,
            SandboxLocale::Pt => &self.pt,
        }
    }

    /// Iterate in the TypeScript object's property order.
    pub fn iter(&self) -> impl Iterator<Item = (SandboxLocale, &str)> {
        [
            (SandboxLocale::En, self.en.as_str()),
            (SandboxLocale::Zh, self.zh.as_str()),
            (SandboxLocale::Ja, self.ja.as_str()),
            (SandboxLocale::Es, self.es.as_str()),
            (SandboxLocale::Fr, self.fr.as_str()),
            (SandboxLocale::De, self.de.as_str()),
            (SandboxLocale::Ru, self.ru.as_str()),
            (SandboxLocale::Pt, self.pt.as_str()),
        ]
        .into_iter()
    }
}

/**
 * Build translations for the existing Client localized-text resolver.
 * The raw model justification is preserved in every translation.
 */
pub fn escalation_display_reason(mode: &str, justification: &str) -> LocalizedText {
    LocalizedText {
        en: en_escalation(mode, justification),
        zh: zh_escalation(mode, justification),
        ja: ja_escalation(mode, justification),
        es: es_escalation(mode, justification),
        fr: fr_escalation(mode, justification),
        de: de_escalation(mode, justification),
        ru: ru_escalation(mode, justification),
        pt: pt_escalation(mode, justification),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_reason_matches_all_verbatim_locale_templates() {
        let reason = escalation_display_reason("workspace-write", "the user asked");
        assert_eq!(
            reason.en,
            "Allow this operation with workspace-write permissions: the user asked"
        );
        assert_eq!(
            reason.zh,
            "允许本次操作使用 workspace-write 权限：the user asked"
        );
        assert_eq!(
            reason.ja,
            "workspace-write 権限でこの操作を許可します：the user asked"
        );
        assert_eq!(
            reason.es,
            "Permitir esta operación con permisos workspace-write: the user asked"
        );
        assert_eq!(
            reason.fr,
            "Autoriser cette opération avec les permissions workspace-write : the user asked"
        );
        assert_eq!(
            reason.de,
            "Diesen Vorgang mit workspace-write-Berechtigungen zulassen: the user asked"
        );
        assert_eq!(
            reason.ru,
            "Разрешить эту операцию с правами workspace-write: the user asked"
        );
        assert_eq!(
            reason.pt,
            "Permitir esta operação com permissões workspace-write: the user asked"
        );
        assert_eq!(reason.iter().count(), 8);
        assert_eq!(
            (fr.escalation)("read-only", "reason"),
            "Autoriser cette opération avec les permissions read-only : reason"
        );
    }
}
