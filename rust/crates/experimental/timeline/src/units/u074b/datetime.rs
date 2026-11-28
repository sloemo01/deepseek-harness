//! Wall-clock presentation helpers for Timeline detail surfaces.

/// Exact machine-readable timestamp used by the oracle's `dateTime` attribute.
pub fn iso_timestamp(ms: f64) -> String {
    crate::units::u053b::time::iso_timestamp(ms)
}

fn parts(ms: f64) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::from_timestamp_millis(ms as i64)
}

/// Deterministic native analogue of `Date.toLocaleString(locale)`.
///
/// Browser ICU data differs by platform, so the native shell owns final locale-specific
/// presentation policy. This helper implements the same calendar-clock content and the
/// conventional ordering/separators of the eight shipped Timeline locales without pulling
/// host ICU into the platform-neutral model layer.
pub fn local_datetime(ms: f64, locale: &str) -> String {
    let Some(date) = parts(ms) else {
        return iso_timestamp(ms);
    };
    let language = locale
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    match language.as_str() {
        "zh" | "ja" => date.format("%Y/%-m/%-d %H:%M:%S").to_string(),
        "de" | "ru" => date.format("%-d.%-m.%Y, %H:%M:%S").to_string(),
        "fr" => date.format("%-d/%-m/%Y %H:%M:%S").to_string(),
        "es" | "pt" => date.format("%-d/%-m/%Y, %H:%M:%S").to_string(),
        _ => date.format("%-m/%-d/%Y, %-I:%M:%S %p").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_and_locale_shapes_are_stable() {
        let ms = chrono::DateTime::parse_from_rfc3339("2026-10-22T03:04:05Z")
            .unwrap()
            .timestamp_millis() as f64;
        assert_eq!(iso_timestamp(ms), "2026-10-22T03:04:05.000Z");
        assert_eq!(local_datetime(ms, "en"), "10/22/2026, 3:04:05 AM");
        assert_eq!(local_datetime(ms, "zh-CN"), "2026/10/22 03:04:05");
    }
}
