//! Per-language installer resources and guarded NSIS string generation.

use super::common::Result;
use dsh_prelude::{
    anyhow::bail,
    serde::{Deserialize, Serialize},
    serde_json::Value,
};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct InstallerLocale {
    pub id: String,
    #[serde(rename = "nsisLanguage")]
    pub nsis_language: String,
    pub strings: BTreeMap<String, String>,
    pub uninstaller: BTreeMap<String, String>,
}

fn valid_language_filename(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 10
        && bytes[..2].iter().all(u8::is_ascii_lowercase)
        && bytes[2] == b'_'
        && bytes[3..5].iter().all(u8::is_ascii_uppercase)
        && name.ends_with(".json")
}

fn dictionary(name: &str, value: Option<&Value>) -> Result<BTreeMap<String, String>> {
    let Some(object) = value.and_then(Value::as_object) else {
        bail!("{name}: expected text dictionary");
    };
    let mut result = BTreeMap::new();
    for (key, value) in object {
        let Some(text) = value.as_str() else {
            bail!("{name}: {key} must be nonempty text");
        };
        if text.trim().is_empty() {
            bail!("{name}: {key} must be nonempty text");
        }
        if text.contains('\u{200b}') || text.contains('\u{feff}') {
            bail!("{name}: {key} contains an invisible locale character");
        }
        result.insert(key.clone(), text.to_owned());
    }
    Ok(result)
}

fn sorted_keys(map: &BTreeMap<String, String>) -> String {
    map.keys().cloned().collect::<Vec<_>>().join(",")
}

fn placeholders(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut output = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '%' {
            let end = (index + 2).min(chars.len());
            output.push(chars[index..end].iter().collect::<String>());
            index = end;
            continue;
        }
        if chars[index] == '/'
            && (index == 0
                || !(chars[index - 1].is_ascii_alphanumeric() || chars[index - 1] == '/'))
            && index + 1 < chars.len()
            && chars[index + 1].is_ascii_uppercase()
        {
            let mut end = index + 1;
            while end < chars.len() && (chars[end].is_ascii_uppercase() || chars[end] == '_') {
                end += 1;
            }
            if end < chars.len() && chars[end] == '=' {
                end += 1;
                while end < chars.len()
                    && (chars[end].is_ascii_alphanumeric() || matches!(chars[end], '_' | '-'))
                {
                    end += 1;
                }
            }
            output.push(chars[index..end].iter().collect::<String>());
            index = end;
            continue;
        }
        index += 1;
    }
    output.join(",")
}

pub fn read_installer_locales(directory: impl AsRef<Path>) -> Result<Vec<InstallerLocale>> {
    let directory = directory.as_ref();
    let mut names: Vec<String> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort_by(|left, right| {
        if left == "en_US.json" {
            std::cmp::Ordering::Less
        } else if right == "en_US.json" {
            std::cmp::Ordering::Greater
        } else {
            left.cmp(right)
        }
    });
    let mut locales = Vec::new();
    for name in names {
        if !valid_language_filename(&name) {
            bail!("{name}: invalid installer language filename");
        }
        let resource: Value =
            dsh_prelude::serde_json::from_str(&fs::read_to_string(directory.join(&name))?)?;
        let Some(object) = resource.as_object() else {
            bail!("{name}: invalid NSIS language identifier");
        };
        let nsis_language = object
            .get("nsisLanguage")
            .and_then(Value::as_str)
            .unwrap_or("");
        if nsis_language.is_empty() || !nsis_language.bytes().all(|byte| byte.is_ascii_uppercase())
        {
            bail!("{name}: invalid NSIS language identifier");
        }
        let strings = dictionary(&name, object.get("strings"))?;
        if strings.keys().any(|key| {
            !key.starts_with("INSTALLER_")
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte == b'_')
        }) {
            bail!("{name}: invalid installer string key");
        }
        locales.push(InstallerLocale {
            id: name.strip_suffix(".json").unwrap().to_owned(),
            nsis_language: nsis_language.to_owned(),
            strings,
            uninstaller: dictionary(&name, object.get("uninstaller"))?,
        });
    }
    for id in [
        "en_US", "zh_CN", "ja_JP", "es_ES", "fr_FR", "de_DE", "ru_RU", "pt_BR",
    ] {
        if !locales.iter().any(|locale| locale.id == id) {
            bail!("installer locales: missing {id}.json");
        }
    }
    let Some(english) = locales.iter().find(|locale| locale.id == "en_US") else {
        bail!("installer locales: missing English strings");
    };
    if english.strings.is_empty() {
        bail!("installer locales: missing English strings");
    }
    if sorted_keys(&english.uninstaller) != "finished,welcome" {
        bail!("installer locales: expected uninstaller welcome and finished text");
    }
    let mut languages = std::collections::HashSet::new();
    for locale in &locales {
        if !languages.insert(locale.nsis_language.clone()) {
            bail!(
                "{}: duplicate NSIS language {}",
                locale.id,
                locale.nsis_language
            );
        }
        for field in ["strings", "uninstaller"] {
            let (expected, actual) = if field == "strings" {
                (&english.strings, &locale.strings)
            } else {
                (&english.uninstaller, &locale.uninstaller)
            };
            if sorted_keys(expected) != sorted_keys(actual) {
                bail!("{}: {field} keys differ from English", locale.id);
            }
            for (key, text) in expected {
                if placeholders(text) != placeholders(&actual[key]) {
                    bail!(
                        "{}: {key} changes format placeholders or commands",
                        locale.id
                    );
                }
            }
        }
    }
    Ok(locales)
}

fn nsis_escape(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '$' => "$$".to_owned(),
            '"' => "$\\\"".to_owned(),
            '\r' => "$\\r".to_owned(),
            '\n' => "$\\n".to_owned(),
            other => other.to_string(),
        })
        .collect()
}

pub fn render_installer_strings(locales: &[InstallerLocale]) -> String {
    let mut output = "; Generated from installer/locales/*.json.\n".to_owned();
    for locale in locales {
        output.push_str(&format!("!ifdef LANG_{}\n", locale.nsis_language));
        for (key, text) in &locale.strings {
            output.push_str(&format!(
                "LangString {key} ${{LANG_{}}} \"{}\"\n",
                locale.nsis_language,
                nsis_escape(text)
            ));
        }
        output.push_str("!endif\n");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping() {
        let locale = InstallerLocale {
            id: "en_US".into(),
            nsis_language: "ENGLISH".into(),
            strings: BTreeMap::from([("INSTALLER_TEST".into(), "a$\"b\nc".into())]),
            uninstaller: BTreeMap::new(),
        };
        assert!(render_installer_strings(&[locale]).contains("a$$$\\\"b$\\nc"));
    }

    #[test]
    fn placeholder_scan() {
        assert_eq!(
            placeholders("x %s /S /LANG=en_US path/ab"),
            "%s,/S,/LANG=en_US"
        );
    }
}
