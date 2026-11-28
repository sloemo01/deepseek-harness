//! Per-language chat dictionary views derived from the canonical generated
//! rows in [`crate::units::u115a::locales`], the chat unit family's single
//! generated data file.
//!
//! These statics materialize each language's `(key, message)` table once on
//! first use; they carry no copied dictionary content of their own. Read
//! behavior matches the original per-language constants: source key order,
//! exact shipped copy, and `&'static` slices through [`LazyLock`].

use std::sync::LazyLock;

use crate::units::u115a::locales::MESSAGES;

fn table(language: &str) -> Vec<(&'static str, &'static str)> {
    MESSAGES
        .iter()
        .filter(|(lang, _, _)| *lang == language)
        .map(|(_, key, message)| (*key, *message))
        .collect()
}

macro_rules! language_table {
    ($name:ident, $language:literal) => {
        /// Derived per-language dictionary table; see module docs.
        pub static $name: LazyLock<Vec<(&'static str, &'static str)>> =
            LazyLock::new(|| table($language));
    };
}

language_table!(EN, "en");
language_table!(ZH, "zh");
language_table!(JA, "ja");
language_table!(ES, "es");
language_table!(FR, "fr");
language_table!(DE, "de");
language_table!(RU, "ru");
language_table!(PT, "pt");
