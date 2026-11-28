use super::copy_data::MESSAGES;
use dsh_ui_prelude::serde_json::{Value, json};
use dsh_ui_prelude::{Catalog, Locale, gpui::App};

/// Models copy follows the application locale, using the embedded source dictionaries.
#[derive(Clone, Copy, Default)]
pub struct ModelsCopy(pub Locale);

impl ModelsCopy {
    /// Sample the current locale on render, rather than caching it at editor creation.
    pub fn current(cx: &App) -> Self {
        Self(
            cx.try_global::<Catalog>()
                .map_or(Locale::En, Catalog::locale),
        )
    }

    /// Look up a Models settings message, with the same English fallback as the client.
    pub fn text(self, key: &str) -> String {
        let locale = Locale::ALL
            .iter()
            .position(|locale| *locale == self.0)
            .unwrap_or(0);
        MESSAGES
            .iter()
            .find_map(|(name, values)| (*name == key).then_some(values[locale]))
            .unwrap_or(key)
            .to_owned()
    }
}

pub(crate) fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}')
}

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
