//! `chat` locale dictionary rows projected from the canonical UI-core tables.
//!
//! The dictionaries themselves live in `dsh-client-ui-core::chat::locale_data`;
//! this compatibility module materializes the generated migration shape without
//! copying message content.

use std::sync::LazyLock;

use dsh_client_ui_core::chat::locale_data;

/// Namespace for these dictionaries.
pub const NS: &str = "chat";

/// `(language, key, message)` rows; `zh` is the key-set source of truth.
pub static MESSAGES: LazyLock<Vec<(&'static str, &'static str, &'static str)>> =
    LazyLock::new(|| {
        let tables: [(&'static str, &'static [(&'static str, &'static str)]); 8] = [
            ("zh", locale_data::ZH),
            ("en", locale_data::EN),
            ("ja", locale_data::JA),
            ("es", locale_data::ES),
            ("fr", locale_data::FR),
            ("de", locale_data::DE),
            ("ru", locale_data::RU),
            ("pt", locale_data::PT),
        ];
        tables
            .into_iter()
            .flat_map(|(language, table)| {
                table
                    .iter()
                    .map(move |(key, message)| (language, *key, *message))
            })
            .collect()
    });
