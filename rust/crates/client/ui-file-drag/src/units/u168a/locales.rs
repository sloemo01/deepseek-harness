//! Locale bundles for `packages/client/ui-file-drag`.

use dsh_ui_prelude::Locale;

pub const KEYS: [&str; 1] = ["failed"];

pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    Some(match locale {
        Locale::En => match key {
            "failed" => "Drag failed. Try again.",
            _ => return None,
        },
        Locale::Zh => match key {
            "failed" => "拖放失败，请重试",
            _ => return None,
        },
        Locale::Ja => match key {
            "failed" => "ドラッグ＆ドロップに失敗しました。もう一度お試しください。",
            _ => return None,
        },
        Locale::Es => match key {
            "failed" => "Error al arrastrar. Intentar otra vez.",
            _ => return None,
        },
        Locale::Fr => match key {
            "failed" => "Le glissement a échoué. Essayer à nouveau.",
            _ => return None,
        },
        Locale::De => match key {
            "failed" => "Ziehen ist fehlgeschlagen. Versuchen Sie es erneut.",
            _ => return None,
        },
        Locale::Ru => match key {
            "failed" => "Перетащить не удалось. Попробуйте еще раз.",
            _ => return None,
        },
        Locale::Pt => match key {
            "failed" => "Falha ao arrastar. Tente novamente.",
            _ => return None,
        },
    })
}
