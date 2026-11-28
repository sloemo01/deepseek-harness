//! Localized account text construction.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::types::LocalizedText;

/// A bound presenter text function: one dictionary key and optional replacement
/// values produce text in every language the plugin supplied.
pub type CliAccountText =
    Arc<dyn Fn(&str, Option<&BTreeMap<String, String>>) -> LocalizedText + Send + Sync>;

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Interpolate `{name}` placeholders exactly like the oracle's `/\{(\w+)\}/g`
/// replacement. Only ASCII word characters form a placeholder; unknown or
/// malformed placeholders remain byte-for-byte as written.
pub fn interpolate(template: &str, params: &BTreeMap<String, String>) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'{' {
            let start = index;
            while index < bytes.len() && bytes[index] != b'{' {
                index += 1;
            }
            out.push_str(&template[start..index]);
            continue;
        }
        let name_start = index + 1;
        let mut end = name_start;
        while end < bytes.len() && is_word(bytes[end]) {
            end += 1;
        }
        if end == name_start || end >= bytes.len() || bytes[end] != b'}' {
            out.push('{');
            index += 1;
            continue;
        }
        let name = &template[name_start..end];
        if let Some(value) = params.get(name) {
            out.push_str(value);
        } else {
            out.push_str(&template[index..=end]);
        }
        index = end + 1;
    }
    out
}

/// Render one key in every language its dictionaries hold, then force the `en`
/// entry to the English rendering as `LocalizedText`'s fallback contract does.
pub fn account_text(
    dictionaries: &BTreeMap<String, BTreeMap<String, String>>,
    key: &str,
    params: Option<&BTreeMap<String, String>>,
) -> LocalizedText {
    let empty = BTreeMap::new();
    let params = params.unwrap_or(&empty);
    let mut text = BTreeMap::new();
    for (language, dictionary) in dictionaries {
        if let Some(template) = dictionary.get(key) {
            text.insert(language.clone(), interpolate(template, params));
        }
    }
    if let Some(template) = dictionaries
        .get("en")
        .and_then(|dictionary| dictionary.get(key))
    {
        text.insert("en".to_string(), interpolate(template, params));
    }
    text
}

/// Bind dictionaries into the function plugin presenters write text with.
pub fn account_text_fn(dictionaries: BTreeMap<String, BTreeMap<String, String>>) -> CliAccountText {
    Arc::new(move |key, params| account_text(&dictionaries, key, params))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionaries() -> BTreeMap<String, BTreeMap<String, String>> {
        BTreeMap::from([
            (
                "en".into(),
                BTreeMap::from([
                    ("status".into(), "Connected".into()),
                    ("signedIn".into(), "Signed in as {name} in {org}.".into()),
                ]),
            ),
            (
                "zh".into(),
                BTreeMap::from([
                    ("status".into(), "已连接".into()),
                    ("signedIn".into(), "已登录为 {org} 的 {name}。".into()),
                ]),
            ),
        ])
    }

    #[test]
    fn renders_a_key_in_every_language() {
        assert_eq!(
            account_text(&dictionaries(), "status", None),
            BTreeMap::from([
                ("en".to_string(), "Connected".to_string()),
                ("zh".to_string(), "已连接".to_string()),
            ])
        );
    }

    #[test]
    fn fills_values_and_leaves_missing_placeholders_as_written() {
        let both = BTreeMap::from([
            ("name".to_string(), "Ada".to_string()),
            ("org".to_string(), "Acme".to_string()),
        ]);
        assert_eq!(
            account_text(&dictionaries(), "signedIn", Some(&both))["en"],
            "Signed in as Ada in Acme."
        );
        let missing = BTreeMap::from([("name".to_string(), "Ada".to_string())]);
        let rendered = account_text(&dictionaries(), "signedIn", Some(&missing));
        assert_eq!(rendered["en"], "Signed in as Ada in {org}.");
        assert_eq!(rendered["zh"], "已登录为 {org} 的 Ada。");
    }

    #[test]
    fn only_ascii_word_placeholders_interpolate() {
        let params = BTreeMap::from([
            ("a_1".to_string(), "yes".to_string()),
            ("é".to_string(), "no".to_string()),
        ]);
        assert_eq!(
            interpolate("{a_1} {é} {} {a-b} {{x}}", &params),
            "yes {é} {} {a-b} {{x}}"
        );
    }
}
