use super::{
    locale_de, locale_en, locale_es, locale_fr, locale_ja, locale_pt, locale_ru, locale_zh,
};

pub fn message(language: &str, key: &str, values: &[(&str, &str)]) -> String {
    let primary = language.split(['-', '_']).next().unwrap_or(language);
    let messages = match primary.to_ascii_lowercase().as_str() {
        "de" => locale_de::MESSAGES,
        "es" => locale_es::MESSAGES,
        "fr" => locale_fr::MESSAGES,
        "ja" => locale_ja::MESSAGES,
        "pt" => locale_pt::MESSAGES,
        "ru" => locale_ru::MESSAGES,
        "zh" => locale_zh::MESSAGES,
        _ => locale_en::MESSAGES,
    };
    let template = messages
        .binary_search_by_key(&key, |(k, _)| *k)
        .map(|i| messages[i].1)
        .unwrap_or(key);
    let mut result = String::new();
    let mut rest = template;
    while let Some((before, braces)) = rest.split_once('{') {
        result.push_str(before);
        if let Some((name, after)) = braces.split_once('}')
            && !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            if let Some((_, value)) = values.iter().find(|(key, _)| *key == name) {
                result.push_str(value);
            } else {
                result.push('{');
                result.push_str(name);
                result.push('}');
            }
            rest = after;
            continue;
        }
        result.push('{');
        rest = braces;
    }
    result.push_str(rest);
    result
}
