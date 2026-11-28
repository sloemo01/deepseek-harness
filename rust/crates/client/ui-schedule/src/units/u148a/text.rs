//! Shared text support: RRULE field projection, `{name}` interpolation, and the
//! namespace-independent translation facade the formatting layer is written
//! against, mirroring the oracle's `Translate<K>` dictionary binding.

use std::collections::BTreeMap;

/// RRULE fields read for presentation; dispatch remains owned by the Host.
///
/// `/^RRULE:(.+)$/m` over the rule text, split on `;` and `=`.
pub fn rrule_rule_fields(rrule: &str) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    for line in rrule.lines() {
        if let Some(rest) = line.strip_prefix("RRULE:") {
            for field in rest.split(';') {
                if let Some((key, value)) = field.split_once('=') {
                    fields.insert(key.to_owned(), value.to_owned());
                }
            }
            break;
        }
    }
    fields
}

/// Replace `{name}` placeholders in one left-to-right pass, matching the Web
/// client's dictionary interpolation: a placeholder without a matching
/// parameter, and text produced by a substitution, stay verbatim.
pub fn interpolate(template: &str, params: &[(&str, String)]) -> String {
    if params.is_empty() {
        return template.to_owned();
    }
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name_len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if name_len > 0 && after[name_len..].starts_with('}') {
            let name = &after[..name_len];
            match params.iter().find(|(n, _)| *n == name) {
                Some((_, value)) => out.push_str(value),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[name_len + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Namespace-independent translator: the frequency, cron-description, unit and
/// relative-time dictionary keys resolve through one binding.
pub trait Translate {
    /// Localized template for `key` with `{name}` substitution applied.
    fn t(&self, key: &str, params: &[(&str, String)]) -> String;

    /// `t(key)` without parameters.
    fn t0(&self, key: &str) -> String {
        self.t(key, &[])
    }
}

/// Numeric parameter shorthand matching the oracle's `{ count: n }` passing.
pub fn num(value: impl std::fmt::Display) -> String {
    value.to_string()
}
