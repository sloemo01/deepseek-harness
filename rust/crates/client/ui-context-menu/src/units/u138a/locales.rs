//! Context-menu operation feedback dictionaries.

use dsh_ui_prelude::Locale;

pub const NAMESPACE: &str = "contextMenu";

/// `(back, failed)` copy for one locale.
pub fn copy(locale: Locale) -> (&'static str, &'static str) {
    match locale {
        Locale::Zh => ("返回", "操作失败，请重试"),
        Locale::En => ("Back", "Could not complete the action. Try again."),
        Locale::Ja => ("戻る", "操作に失敗しました。再試行してください。"),
        Locale::Es => (
            "Atrás",
            "No se pudo completar la acción. Inténtelo de nuevo.",
        ),
        Locale::Fr => ("Retour", "Impossible de terminer l’action. Réessayez."),
        Locale::De => (
            "Zurück",
            "Die Aktion konnte nicht abgeschlossen werden. Versuchen Sie es erneut.",
        ),
        Locale::Ru => ("Назад", "Не удалось выполнить действие. Повторите попытку."),
        Locale::Pt => (
            "Voltar",
            "Não foi possível concluir a ação. Tente novamente.",
        ),
    }
}

pub fn back(locale: Locale) -> &'static str {
    copy(locale).0
}

pub fn failed(locale: Locale) -> &'static str {
    copy(locale).1
}
