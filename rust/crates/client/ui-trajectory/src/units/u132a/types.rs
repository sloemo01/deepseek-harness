pub use dsh_client_ui_core::trajectory::types::*;

/// Format a duration in milliseconds with thousands separators; `—` when
/// unknown, otherwise an integer-millisecond label.
pub fn format_duration_millis(
    milliseconds: Option<f64>,
    t: &crate::units::u132a::locales::Translator,
) -> String {
    let Some(milliseconds) = milliseconds else {
        return "—".to_string();
    };
    if !milliseconds.is_finite() {
        return "—".to_string();
    };
    let integer = format!("{}", milliseconds.round() as i64);
    t.t(
        "unit.milliseconds",
        &[("value", &thousands_separated(&integer))],
    )
}

/// Digits with thousands separators, matching the TypeScript
/// `\B(?=(\d{3})+(?!\d))` insertion.
fn thousands_separated(integer: &str) -> String {
    let (sign, digits) = integer
        .strip_prefix('-')
        .map_or(("", integer), |rest| ("-", rest));
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        let remaining = digits.len() - index;
        if index > 0 && remaining % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

/// Format an elapsed duration given in seconds as a millisecond label.
pub fn format_elapsed_seconds(
    seconds: Option<f64>,
    t: &crate::units::u132a::locales::Translator,
) -> String {
    format_duration_millis(seconds.map(|seconds| seconds * 1_000.0), t)
}
