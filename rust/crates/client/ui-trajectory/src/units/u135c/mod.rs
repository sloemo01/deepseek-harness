//! Migration unit `u135c`: trajectory locale dictionaries.
//!
//! Native port of `packages/client/ui-trajectory/src/client/locales.ts`. The
//! trajectory plugin owns the `trajectory` namespace and registers eight
//! complete dictionaries: Simplified Chinese (the key-set source of truth),
//! English, Japanese, Spanish, French, German, Russian, and Portuguese.
//!
//! The exhaustive tables already exist in this crate as part of the completed
//! `u132a` ledger-engine port. This unit exposes them through the narrow,
//! locale-focused contract the native catalog consumes instead of maintaining
//! a second copy of 1,592 translated strings.

use dsh_ui_prelude::Locale;

pub use crate::units::u132a::locales::{DE, EN, ES, FR, JA, NS, PT, RU, ZH};

/// A key in the trajectory dictionary.
///
/// TypeScript represents this as the string-literal union `keyof typeof zh`.
/// Rust has no string-literal union type, so the owning tables keep the exact
/// key strings and typed presentation code treats values of this alias as
/// dictionary keys rather than arbitrary copy.
pub type TrajectoryKey = &'static str;

/// The namespace-bound translation function shape used by trajectory
/// presentation code (`TranslateNS<'trajectory'>` in TypeScript).
///
/// Parameters are already display strings at this boundary. The central
/// locale catalog owns conversion of arbitrary JSON-like parameter values and
/// fallback through the shared `common` namespace.
pub type TrajectoryTranslate = dyn Fn(&str, Option<&[(&str, &str)]>) -> String;

/// The exact dictionary for one supported UI language, in source key order.
pub fn dictionary(locale: Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        Locale::Zh => ZH,
        Locale::En => EN,
        Locale::Ja => JA,
        Locale::Es => ES,
        Locale::Fr => FR,
        Locale::De => DE,
        Locale::Ru => RU,
        Locale::Pt => PT,
    }
}

/// The dictionaries in the same order as the TypeScript registration object
/// `{ zh, en, ja, es, fr, de, ru, pt }`.
pub fn dictionaries() -> [(Locale, &'static [(&'static str, &'static str)]); 8] {
    [
        (Locale::Zh, ZH),
        (Locale::En, EN),
        (Locale::Ja, JA),
        (Locale::Es, ES),
        (Locale::Fr, FR),
        (Locale::De, DE),
        (Locale::Ru, RU),
        (Locale::Pt, PT),
    ]
}

/// Resolve an owned trajectory key in exactly one dictionary.
///
/// This function deliberately performs no cross-locale fallback: fallback is
/// a central locale-service policy (active locale, then English/common as the
/// composition requires), while dictionary registration needs to distinguish
/// an absent key from a translated one.
pub fn lookup(locale: Locale, key: TrajectoryKey) -> Option<&'static str> {
    dictionary(locale)
        .iter()
        .find_map(|&(name, value)| (name == key).then_some(value))
}

/// Interpolate `{name}` holes in an already selected template.
///
/// Supplied holes are replaced globally and unknown holes remain intact,
/// matching the locale service contract exercised by the TypeScript tests.
pub fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    let bytes = template.as_bytes();
    let mut output = String::with_capacity(template.len());
    let mut copied = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'{' {
            index += 1;
            continue;
        }
        let name_start = index + 1;
        let mut name_end = name_start;
        while name_end < bytes.len()
            && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_')
        {
            name_end += 1;
        }
        if name_end == name_start || bytes.get(name_end) != Some(&b'}') {
            index += 1;
            continue;
        }
        let name = &template[name_start..name_end];
        if let Some((_, value)) = params.iter().find(|(param, _)| *param == name) {
            output.push_str(&template[copied..index]);
            output.push_str(value);
            copied = name_end + 1;
        }
        index = name_end + 1;
    }
    output.push_str(&template[copied..]);
    output
}

/// Namespace-bound dictionary translator for pure presentation logic.
///
/// This mirrors the locale service's owned-dictionary chain (`active` then
/// English then the key itself) and uses [`interpolate`]'s single-pass hole
/// replacement. It intentionally does not know the shared `common` namespace;
/// composed GPUI code should normally ask the central catalog instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Translator {
    locale: Locale,
}

impl Translator {
    /// Bind a translator to one active locale.
    pub fn new(locale: Locale) -> Self {
        Self { locale }
    }

    /// The active locale this translator reads.
    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// Resolve copy without interpolation through the active dictionary,
    /// then English, then the key itself.
    pub fn text(&self, key: TrajectoryKey) -> String {
        lookup(self.locale, key)
            .or_else(|| lookup(Locale::En, key))
            .unwrap_or(key)
            .to_string()
    }

    /// Translate and substitute `{name}` holes in one pass.
    pub fn t(&self, key: TrajectoryKey, params: &[(&str, &str)]) -> String {
        interpolate(&self.text(key), params)
    }
}

/// Convenience free function over [`Translator::t`].
pub fn translate(locale: Locale, key: TrajectoryKey, params: &[(&str, &str)]) -> String {
    Translator::new(locale).t(key, params)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(table: &[(&str, &str)]) -> impl Iterator<Item = &str> + '_ {
        table.iter().map(|&(key, _)| key)
    }

    #[test]
    fn all_eight_dictionaries_cover_the_chinese_key_set_in_order() {
        assert_eq!(NS, "trajectory");
        for (locale, table) in dictionaries() {
            assert_eq!(table.len(), 199, "{locale:?}");
            assert!(
                keys(table).eq(keys(ZH)),
                "dictionary key order differs for {locale:?}"
            );
        }
    }

    #[test]
    fn lookup_returns_exact_oracle_copy_without_fallback() {
        assert_eq!(lookup(Locale::Zh, "view.trajectory"), Some("轨迹"));
        assert_eq!(lookup(Locale::En, "group.step"), Some("Step {step}"));
        assert_eq!(
            lookup(Locale::Fr, "timing.showLocalTime"),
            Some("Afficher l'heure locale")
        );
        assert_eq!(
            lookup(Locale::Pt, "layout.compactionInterrupted"),
            Some("A compactação foi interrompida antes da conclusão.")
        );
        assert_eq!(lookup(Locale::En, "missing.key"), None);
    }

    #[test]
    fn interpolation_replaces_known_holes_and_preserves_unknown_holes() {
        assert_eq!(
            interpolate(
                lookup(Locale::En, "request.retryProgress").unwrap(),
                &[("retry", "2")]
            ),
            "2/{maximum}"
        );
        assert_eq!(
            interpolate(
                lookup(Locale::Zh, "layout.toolsChanged").unwrap(),
                &[("added", "3"), ("removed", "1")]
            ),
            "新增 3 个，移除 1 个"
        );
        assert_eq!(
            interpolate(
                "{first} {first-name} {é}",
                &[("first", "{second}"), ("second", "wrong")]
            ),
            "{second} {first-name} {é}"
        );
    }

    #[test]
    fn translator_interpolates_without_rescanning_replacement_text() {
        let translator = Translator::new(Locale::En);
        assert_eq!(
            translator.t("layout.toolAdded", &[("name", "bash")]),
            "Tool added: bash"
        );
        assert_eq!(
            translate(Locale::Zh, "group.step", &[("step", "2")]),
            "第 2 步"
        );
        assert_eq!(
            translate(
                Locale::En,
                "request.retryProgress",
                &[("retry", "{maximum}")]
            ),
            "{maximum}/{maximum}"
        );
    }
}
