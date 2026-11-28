use dsh_ui_prelude::Locale;

/// Keys of the `approval` namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ApprovalKey {
    Waiting,
    DetailAria,
    Escalation,
    Reject,
    Allow,
    AllowOnce,
    AllowAlways,
}

/// Locale-owned approval copy. The strings are verbatim migrations of the
/// browser dictionaries; interpolation keeps `{toolName}` token syntax.
#[derive(Clone, Copy, Debug)]
pub struct ApprovalCopy {
    pub waiting: &'static str,
    pub detail_aria: &'static str,
    pub escalation: &'static str,
    pub reject: &'static str,
    pub allow: &'static str,
    pub allow_once: &'static str,
    pub allow_always: &'static str,
}

impl ApprovalCopy {
    pub fn escalation(&self, tool_name: &str) -> String {
        self.escalation.replace("{toolName}", tool_name)
    }

    pub fn get(&self, key: ApprovalKey) -> &'static str {
        match key {
            ApprovalKey::Waiting => self.waiting,
            ApprovalKey::DetailAria => self.detail_aria,
            ApprovalKey::Escalation => self.escalation,
            ApprovalKey::Reject => self.reject,
            ApprovalKey::Allow => self.allow,
            ApprovalKey::AllowOnce => self.allow_once,
            ApprovalKey::AllowAlways => self.allow_always,
        }
    }
}

pub const ZH: ApprovalCopy = ApprovalCopy {
    waiting: "等待审批",
    detail_aria: "审批详情",
    escalation: "工具 {toolName} 请求越权执行",
    reject: "拒绝",
    allow: "允许",
    allow_once: "允许一次",
    allow_always: "始终允许",
};

pub const EN: ApprovalCopy = ApprovalCopy {
    waiting: "Waiting for approval",
    detail_aria: "Approval details",
    escalation: "Tool {toolName} requests privileged execution",
    reject: "Reject",
    allow: "Allow",
    allow_once: "Allow once",
    allow_always: "Always allow",
};

pub const JA: ApprovalCopy = ApprovalCopy {
    waiting: "承認待ち",
    detail_aria: "承認の詳細",
    escalation: "ツール {toolName} が特権実行を要求しています",
    reject: "拒否",
    allow: "許可",
    allow_once: "1 回だけ許可",
    allow_always: "常に許可",
};

pub const ES: ApprovalCopy = ApprovalCopy {
    waiting: "Esperando aprobación",
    detail_aria: "Detalles de aprobación",
    escalation: "La herramienta {toolName} solicita ejecución privilegiada",
    reject: "Rechazar",
    allow: "Permitir",
    allow_once: "permitir una vez",
    allow_always: "Permitir siempre",
};

pub const FR: ApprovalCopy = ApprovalCopy {
    waiting: "En attente d'approbation",
    detail_aria: "Détails de l'approbation",
    escalation: "L'outil {toolName} demande une exécution privilégiée",
    reject: "Rejeter",
    allow: "Autoriser",
    allow_once: "Autoriser une fois",
    allow_always: "Toujours autoriser",
};

pub const DE: ApprovalCopy = ApprovalCopy {
    waiting: "Warten auf Genehmigung",
    detail_aria: "Einzelheiten zur Genehmigung",
    escalation: "Tool {toolName} fordert privilegierte Ausführung an",
    reject: "Ablehnen",
    allow: "Erlauben",
    allow_once: "Einmal zulassen",
    allow_always: "Immer zulassen",
};

pub const RU: ApprovalCopy = ApprovalCopy {
    waiting: "Ожидание одобрения",
    detail_aria: "Детали утверждения",
    escalation: "Инструмент {toolName} запрашивает привилегированное выполнение",
    reject: "Отклонить",
    allow: "Разрешить",
    allow_once: "Разрешить один раз",
    allow_always: "Всегда разрешать",
};

pub const PT: ApprovalCopy = ApprovalCopy {
    waiting: "Aguardando aprovação",
    detail_aria: "Detalhes de aprovação",
    escalation: "A ferramenta {toolName} solicita execução privilegiada",
    reject: "Rejeitar",
    allow: "Permitir",
    allow_once: "Permitir uma vez",
    allow_always: "Sempre permitir",
};

pub const fn copy_for_locale(locale: Locale) -> ApprovalCopy {
    match locale {
        Locale::Zh => ZH,
        Locale::En => EN,
        Locale::Ja => JA,
        Locale::Es => ES,
        Locale::Fr => FR,
        Locale::De => DE,
        Locale::Ru => RU,
        Locale::Pt => PT,
    }
}
