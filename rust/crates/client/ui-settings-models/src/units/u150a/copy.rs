//! Local lexical and JSON helpers matching the TypeScript oracle.

use dsh_ui_prelude::serde_json::{Value, json};

/// JavaScript `trim` over the source's ECMAScript whitespace set, excluding U+0085.
pub(crate) fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}')
}

/// Keep integral capacities integral in JSON, as the browser object did.
pub(crate) fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 {
        if (0.0..u64::MAX as f64).contains(&value) {
            return json!(value as u64);
        }
        if (i64::MIN as f64..0.0).contains(&value) {
            return json!(value as i64);
        }
    }
    json!(value)
}
