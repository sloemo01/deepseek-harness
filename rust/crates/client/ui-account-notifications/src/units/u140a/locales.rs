//! Close-control copy owned by account notifications.

use dsh_ui_prelude::Locale;

/// Locale namespace registered by the client plugin.
pub const NAMESPACE: &str = "account.notifications";

/// Resolve one account-notification string, falling back to English as the
/// locale catalog does for an incomplete translation.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    if key != "close" {
        return None;
    }
    Some(match locale {
        Locale::En => "Close",
        Locale::Zh => "关闭",
        Locale::Ja => "閉じる",
        Locale::Es => "Cerrar",
        Locale::Fr => "Fermer",
        Locale::De => "Schließen",
        Locale::Ru => "Закрыть",
        Locale::Pt => "Fechar",
    })
}

/// Close-control copy in the requested language.
pub fn close_label(locale: Locale) -> &'static str {
    lookup(locale, "close").unwrap_or("Close")
}

/// The complete dictionary contribution for one locale in source key order.
pub fn entries(locale: Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        Locale::En => &[("close", "Close")],
        Locale::Zh => &[("close", "关闭")],
        Locale::Ja => &[("close", "閉じる")],
        Locale::Es => &[("close", "Cerrar")],
        Locale::Fr => &[("close", "Fermer")],
        Locale::De => &[("close", "Schließen")],
        Locale::Ru => &[("close", "Закрыть")],
        Locale::Pt => &[("close", "Fechar")],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_copy_matches_every_source_dictionary() {
        assert_eq!(close_label(Locale::En), "Close");
        assert_eq!(close_label(Locale::Zh), "关闭");
        assert_eq!(close_label(Locale::Ja), "閉じる");
        assert_eq!(close_label(Locale::Es), "Cerrar");
        assert_eq!(close_label(Locale::Fr), "Fermer");
        assert_eq!(close_label(Locale::De), "Schließen");
        assert_eq!(close_label(Locale::Ru), "Закрыть");
        assert_eq!(close_label(Locale::Pt), "Fechar");
    }
}
