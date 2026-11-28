//! Locale-owned copy shared by the connector-account surfaces.

use dsh_ui_prelude::Locale;

pub const NS: &str = "connectorAccount";
pub const KEYS: [&str; 5] = [
    "close",
    "action.cancel",
    "activation.later",
    "failure.details",
    "notice.action-failed",
];

/// Exact dictionary lookup. English is the built-in fallback, matching the client locale runtime.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    let table: &[(&str, &str)] = match locale {
        Locale::Zh => &[
            ("close", "关闭"),
            ("action.cancel", "取消"),
            ("activation.later", "稍后"),
            ("failure.details", "排障信息：{details}"),
            ("notice.action-failed", "操作未完成，请重试"),
        ],
        Locale::En => &[
            ("close", "Close"),
            ("action.cancel", "Cancel"),
            ("activation.later", "Later"),
            ("failure.details", "Diagnostic: {details}"),
            (
                "notice.action-failed",
                "The action did not finish. Try again.",
            ),
        ],
        Locale::Ja => &[
            ("close", "閉じる"),
            ("action.cancel", "キャンセル"),
            ("activation.later", "後で"),
            ("failure.details", "診断情報：{details}"),
            (
                "notice.action-failed",
                "操作が完了しませんでした。もう一度お試しください。",
            ),
        ],
        Locale::Es => &[
            ("close", "Cerrar"),
            ("action.cancel", "Cancelar"),
            ("activation.later", "Más tarde"),
            ("failure.details", "Diagnóstico: {details}"),
            (
                "notice.action-failed",
                "La acción no se completó. Inténtelo de nuevo.",
            ),
        ],
        Locale::Fr => &[
            ("close", "Fermer"),
            ("action.cancel", "Annuler"),
            ("activation.later", "Plus tard"),
            ("failure.details", "Diagnostic\u{a0}: {details}"),
            (
                "notice.action-failed",
                "L’action n’a pas abouti. Réessayez.",
            ),
        ],
        Locale::De => &[
            ("close", "Schließen"),
            ("action.cancel", "Abbrechen"),
            ("activation.later", "Später"),
            ("failure.details", "Diagnose: {details}"),
            (
                "notice.action-failed",
                "Die Aktion wurde nicht abgeschlossen. Versuchen Sie es erneut.",
            ),
        ],
        Locale::Ru => &[
            ("close", "Закрыть"),
            ("action.cancel", "Отмена"),
            ("activation.later", "Позже"),
            ("failure.details", "Диагностика: {details}"),
            (
                "notice.action-failed",
                "Действие не завершено. Повторите попытку.",
            ),
        ],
        Locale::Pt => &[
            ("close", "Fechar"),
            ("action.cancel", "Cancelar"),
            ("activation.later", "Mais tarde"),
            ("failure.details", "Diagnóstico: {details}"),
            (
                "notice.action-failed",
                "A ação não foi concluída. Tente novamente.",
            ),
        ],
    };
    table.iter().find_map(|(k, v)| (*k == key).then_some(*v))
}

pub fn translate(locale: Locale, key: &str) -> &'static str {
    lookup(locale, key)
        .or_else(|| lookup(Locale::En, key))
        .or_else(|| lookup(Locale::Zh, key))
        .unwrap_or("")
}

pub fn failure_details(locale: Locale, details: &[String]) -> String {
    translate(locale, "failure.details").replace("{details}", &details.join(" · "))
}
