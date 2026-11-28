//! Exact `workflowRun` namespace dictionaries from `src/client/locales.ts`.

use dsh_ui_prelude::Locale;

use super::model::WorkflowRunStatus;

pub const NAMESPACE: &str = "workflowRun";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkflowRunKey {
    RunTitle,
    RunMembersOne,
    RunMembersOther,
    RunEmpty,
    PhaseUnassigned,
    PhaseEmpty,
    StatusCountRunning,
    StatusCountCompleted,
    StatusCountFailed,
    StatusCountCancelled,
    StatusCountInterrupted,
    MemberEmpty,
    MemberOpen,
    StatusRunning,
    StatusCompleted,
    StatusFailed,
    StatusCancelled,
    StatusInterrupted,
}

impl WorkflowRunKey {
    pub const fn key(self) -> &'static str {
        match self {
            Self::RunTitle => "run.title",
            Self::RunMembersOne => "run.members.one",
            Self::RunMembersOther => "run.members.other",
            Self::RunEmpty => "run.empty",
            Self::PhaseUnassigned => "phase.unassigned",
            Self::PhaseEmpty => "phase.empty",
            Self::StatusCountRunning => "statusCount.running",
            Self::StatusCountCompleted => "statusCount.completed",
            Self::StatusCountFailed => "statusCount.failed",
            Self::StatusCountCancelled => "statusCount.cancelled",
            Self::StatusCountInterrupted => "statusCount.interrupted",
            Self::MemberEmpty => "member.empty",
            Self::MemberOpen => "member.open",
            Self::StatusRunning => "status.running",
            Self::StatusCompleted => "status.completed",
            Self::StatusFailed => "status.failed",
            Self::StatusCancelled => "status.cancelled",
            Self::StatusInterrupted => "status.interrupted",
        }
    }
}

pub const fn status_key(status: WorkflowRunStatus) -> WorkflowRunKey {
    match status {
        WorkflowRunStatus::Running => WorkflowRunKey::StatusRunning,
        WorkflowRunStatus::Completed => WorkflowRunKey::StatusCompleted,
        WorkflowRunStatus::Failed => WorkflowRunKey::StatusFailed,
        WorkflowRunStatus::Cancelled => WorkflowRunKey::StatusCancelled,
        WorkflowRunStatus::Interrupted => WorkflowRunKey::StatusInterrupted,
    }
}

pub const fn status_count_key(status: WorkflowRunStatus) -> WorkflowRunKey {
    match status {
        WorkflowRunStatus::Running => WorkflowRunKey::StatusCountRunning,
        WorkflowRunStatus::Completed => WorkflowRunKey::StatusCountCompleted,
        WorkflowRunStatus::Failed => WorkflowRunKey::StatusCountFailed,
        WorkflowRunStatus::Cancelled => WorkflowRunKey::StatusCountCancelled,
        WorkflowRunStatus::Interrupted => WorkflowRunKey::StatusCountInterrupted,
    }
}

/// Message lookup with the same locale fallback chain as the client catalog:
/// selected language, English, then the zh key-set source.
pub fn message(locale: Locale, key: WorkflowRunKey) -> &'static str {
    let key = key.key();
    for language in [locale, Locale::En, Locale::Zh] {
        if let Some(message) = dictionary(language)
            .iter()
            .find_map(|(candidate, message)| (*candidate == key).then_some(*message))
        {
            return message;
        }
    }
    unreachable!("workflowRun dictionaries cover every declared key")
}

pub fn format(locale: Locale, key: WorkflowRunKey, args: &[(&str, &str)]) -> String {
    let mut message = message(locale, key).to_owned();
    for (name, value) in args {
        message = message.replace(&format!("{{{name}}}"), value);
    }
    message
}

pub fn member_count(locale: Locale, count: usize) -> String {
    let key = if count == 1 {
        WorkflowRunKey::RunMembersOne
    } else {
        WorkflowRunKey::RunMembersOther
    };
    format(locale, key, &[("count", &count.to_string())])
}

pub fn status_count(locale: Locale, status: WorkflowRunStatus, count: usize) -> String {
    format(
        locale,
        status_count_key(status),
        &[("count", &count.to_string())],
    )
}

pub fn status_text(locale: Locale, status: WorkflowRunStatus) -> &'static str {
    message(locale, status_key(status))
}

pub fn readable_phase(locale: Locale, phase: Option<&str>) -> String {
    match phase {
        None => message(locale, WorkflowRunKey::PhaseUnassigned).to_owned(),
        Some("") => message(locale, WorkflowRunKey::PhaseEmpty).to_owned(),
        Some(phase) => phase.to_owned(),
    }
}

pub fn readable_member(locale: Locale, label: &str) -> String {
    if label.is_empty() {
        message(locale, WorkflowRunKey::MemberEmpty).to_owned()
    } else {
        label.to_owned()
    }
}

pub fn open_member(locale: Locale, name: &str) -> String {
    format(locale, WorkflowRunKey::MemberOpen, &[("name", name)])
}

fn dictionary(locale: Locale) -> &'static [(&'static str, &'static str)] {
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

const ZH: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "{count} 个成员"),
    ("run.members.other", "{count} 个成员"),
    ("run.empty", "没有启动成员"),
    ("phase.unassigned", "未分阶段"),
    ("phase.empty", "空阶段名"),
    ("statusCount.running", "运行中 {count}"),
    ("statusCount.completed", "已完成 {count}"),
    ("statusCount.failed", "失败 {count}"),
    ("statusCount.cancelled", "已取消 {count}"),
    ("statusCount.interrupted", "已中断 {count}"),
    ("member.empty", "空成员名"),
    ("member.open", "打开 {name}"),
    ("status.running", "运行中"),
    ("status.completed", "已完成"),
    ("status.failed", "失败"),
    ("status.cancelled", "已取消"),
    ("status.interrupted", "已中断"),
];

const EN: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "{count} member"),
    ("run.members.other", "{count} members"),
    ("run.empty", "No members started"),
    ("phase.unassigned", "Unphased"),
    ("phase.empty", "Empty phase name"),
    ("statusCount.running", "Running {count}"),
    ("statusCount.completed", "Completed {count}"),
    ("statusCount.failed", "Failed {count}"),
    ("statusCount.cancelled", "Cancelled {count}"),
    ("statusCount.interrupted", "Interrupted {count}"),
    ("member.empty", "Empty member name"),
    ("member.open", "Open {name}"),
    ("status.running", "Running"),
    ("status.completed", "Completed"),
    ("status.failed", "Failed"),
    ("status.cancelled", "Cancelled"),
    ("status.interrupted", "Interrupted"),
];

const JA: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "{count}人のメンバー"),
    ("run.members.other", "{count}人のメンバー"),
    ("run.empty", "開始されたメンバーはいません"),
    ("phase.unassigned", "フェーズなし"),
    ("phase.empty", "フェーズ名が空です"),
    ("statusCount.running", "実行中 {count}"),
    ("statusCount.completed", "完了 {count}"),
    ("statusCount.failed", "失敗 {count}"),
    ("statusCount.cancelled", "キャンセル {count}"),
    ("statusCount.interrupted", "中断 {count}"),
    ("member.empty", "メンバー名が空です"),
    ("member.open", "{name}を開く"),
    ("status.running", "実行中"),
    ("status.completed", "完了"),
    ("status.failed", "失敗"),
    ("status.cancelled", "キャンセル"),
    ("status.interrupted", "中断"),
];

const ES: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "Miembro de {count}"),
    ("run.members.other", "Miembros de {count}"),
    ("run.empty", "Ningún miembro comenzó"),
    ("phase.unassigned", "sin fases"),
    ("phase.empty", "Nombre de fase vacío"),
    ("statusCount.running", "Ejecutando {count}"),
    ("statusCount.completed", "Completado {count}"),
    ("statusCount.failed", "Error {count}"),
    ("statusCount.cancelled", "Cancelado {count}"),
    ("statusCount.interrupted", "Interrumpido {count}"),
    ("member.empty", "Nombre de miembro vacío"),
    ("member.open", "Abrir {name}"),
    ("status.running", "corriendo"),
    ("status.completed", "Completado"),
    ("status.failed", "Fallido"),
    ("status.cancelled", "Cancelado"),
    ("status.interrupted", "interrumpido"),
];

const FR: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "Membre {count}"),
    ("run.members.other", "Membres {count}"),
    ("run.empty", "Aucun membre n'a commencé"),
    ("phase.unassigned", "Sans phase"),
    ("phase.empty", "Nom de phase vide"),
    ("statusCount.running", "Exécution de {count}"),
    ("statusCount.completed", "Terminé {count}"),
    ("statusCount.failed", "Échec du {count}"),
    ("statusCount.cancelled", "Annulé {count}"),
    ("statusCount.interrupted", "{count} interrompu"),
    ("member.empty", "Nom du membre vide"),
    ("member.open", "Ouvrir {name}"),
    ("status.running", "Courir"),
    ("status.completed", "Terminé"),
    ("status.failed", "Échec"),
    ("status.cancelled", "Annulé"),
    ("status.interrupted", "Interrompu"),
];

const DE: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "{count}-Mitglied"),
    ("run.members.other", "{count}-Mitglieder"),
    ("run.empty", "Keine Mitglieder gestartet"),
    ("phase.unassigned", "Unphasiert"),
    ("phase.empty", "Leerer Phasenname"),
    ("statusCount.running", "Ausführen von {count}"),
    ("statusCount.completed", "{count} abgeschlossen"),
    ("statusCount.failed", "Fehlgeschlagen {count}"),
    ("statusCount.cancelled", "Storniert {count}"),
    ("statusCount.interrupted", "Unterbrochen {count}"),
    ("member.empty", "Leerer Mitgliedsname"),
    ("member.open", "Öffnen Sie {name}"),
    ("status.running", "Laufen"),
    ("status.completed", "Abgeschlossen"),
    ("status.failed", "Fehlgeschlagen"),
    ("status.cancelled", "Abgesagt"),
    ("status.interrupted", "Unterbrochen"),
];

const RU: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "Участник {count}"),
    ("run.members.other", "Участники {count}"),
    ("run.empty", "Ни один из участников не стартовал"),
    ("phase.unassigned", "Нефазированный"),
    ("phase.empty", "Пустое имя фазы"),
    ("statusCount.running", "Запуск {count}"),
    ("statusCount.completed", "Завершено {count}"),
    ("statusCount.failed", "Ошибка {count}"),
    ("statusCount.cancelled", "Отменено {count}"),
    ("statusCount.interrupted", "Прервано {count}"),
    ("member.empty", "Пустое имя участника"),
    ("member.open", "Открыть {name}"),
    ("status.running", "Бег"),
    ("status.completed", "Завершено"),
    ("status.failed", "Не удалось"),
    ("status.cancelled", "Отменено"),
    ("status.interrupted", "Прерванный"),
];

const PT: &[(&str, &str)] = &[
    ("run.title", "{name}"),
    ("run.members.one", "{count} membro"),
    ("run.members.other", "{count} membros"),
    ("run.empty", "Nenhum membro começou"),
    ("phase.unassigned", "Sem fases"),
    ("phase.empty", "Nome da fase vazia"),
    ("statusCount.running", "Executando {count}"),
    ("statusCount.completed", "Concluído {count}"),
    ("statusCount.failed", "Falha {count}"),
    ("statusCount.cancelled", "Cancelado {count}"),
    ("statusCount.interrupted", "Interrompido {count}"),
    ("member.empty", "Nome de membro vazio"),
    ("member.open", "Abra {name}"),
    ("status.running", "Correndo"),
    ("status.completed", "Concluído"),
    ("status.failed", "Falha"),
    ("status.cancelled", "Cancelado"),
    ("status.interrupted", "Interrompido"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_cover_every_key_in_every_language() {
        for locale in Locale::ALL {
            let table = dictionary(locale);
            for key in [
                WorkflowRunKey::RunTitle,
                WorkflowRunKey::RunMembersOne,
                WorkflowRunKey::RunMembersOther,
                WorkflowRunKey::RunEmpty,
                WorkflowRunKey::PhaseUnassigned,
                WorkflowRunKey::PhaseEmpty,
                WorkflowRunKey::StatusCountRunning,
                WorkflowRunKey::StatusCountCompleted,
                WorkflowRunKey::StatusCountFailed,
                WorkflowRunKey::StatusCountCancelled,
                WorkflowRunKey::StatusCountInterrupted,
                WorkflowRunKey::MemberEmpty,
                WorkflowRunKey::MemberOpen,
                WorkflowRunKey::StatusRunning,
                WorkflowRunKey::StatusCompleted,
                WorkflowRunKey::StatusFailed,
                WorkflowRunKey::StatusCancelled,
                WorkflowRunKey::StatusInterrupted,
            ] {
                assert!(table.iter().any(|(k, _)| *k == key.key()), "{locale:?}");
            }
            assert_eq!(table.len(), 18);
        }
    }

    #[test]
    fn formats_plural_and_member_copy() {
        assert_eq!(member_count(Locale::En, 1), "1 member");
        assert_eq!(member_count(Locale::En, 2), "2 members");
        assert_eq!(member_count(Locale::Zh, 2), "2 个成员");
        assert_eq!(open_member(Locale::En, "worker"), "Open worker");
    }
}
