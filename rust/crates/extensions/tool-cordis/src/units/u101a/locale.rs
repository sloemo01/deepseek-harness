//! Source-owned plugin locale dictionaries, embedded byte-for-byte.

/// Session-facing tool row (`locale/*.json`).
pub mod session {
    pub const DE: &str = include_str!("locale/de.json");
    pub const EN: &str = include_str!("locale/en.json");
    pub const ES: &str = include_str!("locale/es.json");
    pub const FR: &str = include_str!("locale/fr.json");
    pub const JA: &str = include_str!("locale/ja.json");
    pub const PT: &str = include_str!("locale/pt.json");
    pub const RU: &str = include_str!("locale/ru.json");
    pub const ZH: &str = include_str!("locale/zh.json");
}

/// Host provider row (`locale/host/*.json`).
pub mod host {
    pub const DE: &str = include_str!("locale/host/de.json");
    pub const EN: &str = include_str!("locale/host/en.json");
    pub const ES: &str = include_str!("locale/host/es.json");
    pub const FR: &str = include_str!("locale/host/fr.json");
    pub const JA: &str = include_str!("locale/host/ja.json");
    pub const PT: &str = include_str!("locale/host/pt.json");
    pub const RU: &str = include_str!("locale/host/ru.json");
    pub const ZH: &str = include_str!("locale/host/zh.json");
}

/// Look up one embedded dictionary by its exact package export locale key.
pub fn session_locale(locale: &str) -> Option<&'static str> {
    match locale {
        "de" => Some(session::DE),
        "en" => Some(session::EN),
        "es" => Some(session::ES),
        "fr" => Some(session::FR),
        "ja" => Some(session::JA),
        "pt" => Some(session::PT),
        "ru" => Some(session::RU),
        "zh" => Some(session::ZH),
        _ => None,
    }
}

/// Look up one Host-entry dictionary by its exact package export locale key.
pub fn host_locale(locale: &str) -> Option<&'static str> {
    match locale {
        "de" => Some(host::DE),
        "en" => Some(host::EN),
        "es" => Some(host::ES),
        "fr" => Some(host::FR),
        "ja" => Some(host::JA),
        "pt" => Some(host::PT),
        "ru" => Some(host::RU),
        "zh" => Some(host::ZH),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn english_titles_are_exact() {
        let session: serde_json::Value = serde_json::from_str(super::session::EN).unwrap();
        let host: serde_json::Value = serde_json::from_str(super::host::EN).unwrap();
        assert_eq!(session["meta"]["title"], "tool-cordis");
        assert_eq!(host["meta"]["title"], "tool-cordis/host");
    }
}
