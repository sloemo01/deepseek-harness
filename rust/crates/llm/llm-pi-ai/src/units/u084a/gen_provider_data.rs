//! Deterministic provider-metadata generation helpers from `scripts/gen-provider-data.ts`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::model::PiAiProviderInfo;

/// Endpoint variables read by API implementations outside AuthContext.
pub fn supplemented_base_url_env(provider_id: &str) -> Vec<&'static str> {
    match provider_id {
        "azure" => vec!["AZURE_OPENAI_BASE_URL", "AZURE_OPENAI_RESOURCE_NAME"],
        "amazon-bedrock" => vec!["AWS_REGION", "AWS_DEFAULT_REGION"],
        "google-vertex" => vec![
            "GOOGLE_CLOUD_PROJECT",
            "GCLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
        ],
        _ => Vec::new(),
    }
}

/// TypeScript-printer spelling for the simple string literals this generated file uses.
pub fn quote_ts_string(value: &str) -> String {
    let mut out = String::from("'");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if !ch.is_ascii() || ch.is_control() => {
                out.push_str(&format!("\\u{:04X}", ch as u32))
            }
            ch => out.push(ch),
        }
    }
    out.push('\'');
    out
}

/// Insert newly discovered names after their predecessor in the resolver.
pub fn merge_resolver_names(into: &mut Vec<String>, sequence: &[String]) {
    for (index, name) in sequence.iter().enumerate() {
        if into.contains(name) {
            continue;
        }
        let position = if index == 0 {
            0
        } else {
            into.iter()
                .position(|existing| existing == &sequence[index - 1])
                .map(|position| position + 1)
                .unwrap_or(0)
        };
        into.insert(position, name.clone());
    }
}

/// Extract `{UPPERCASE_ENV}` placeholders in first-appearance order.
pub fn base_url_placeholders(url: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = url.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'{' {
            index += 1;
            continue;
        }
        let Some(end) = url[index + 1..].find('}').map(|end| index + 1 + end) else {
            break;
        };
        let name = &url[index + 1..end];
        if !name.is_empty()
            && name.bytes().enumerate().all(|(i, byte)| {
                if i == 0 {
                    byte.is_ascii_uppercase()
                } else {
                    byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                }
            })
            && !out.iter().any(|existing| existing == name)
        {
            out.push(name.to_owned());
        }
        index = end + 1;
    }
    out
}

/// Input facts the dev-time generator obtains by probing an installed provider.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProbeData {
    pub id: String,
    pub env: Vec<String>,
    pub provider_base_url: Option<String>,
    pub model_base_urls: Vec<String>,
}

/// Generate display metadata from already-probed provider facts.
pub fn provider_data_from_probe(probe: &ProviderProbeData) -> PiAiProviderInfo {
    let urls = &probe.model_base_urls;
    let fixed = probe.provider_base_url.clone().or_else(|| {
        (!urls.is_empty() && urls.iter().all(|url| url == &urls[0])).then(|| urls[0].clone())
    });
    let mut base_env = Vec::<String>::new();
    for name in supplemented_base_url_env(&probe.id) {
        if !base_env.iter().any(|existing| existing == name) {
            base_env.push(name.to_owned());
        }
    }
    for url in probe
        .provider_base_url
        .iter()
        .chain(probe.model_base_urls.iter())
    {
        for name in base_url_placeholders(url) {
            if !base_env.contains(&name) {
                base_env.push(name);
            }
        }
    }
    PiAiProviderInfo {
        id: probe.id.clone(),
        env: probe.env.clone(),
        default_base_url: fixed.filter(|url| !url.contains('{')),
        base_url_env: (!base_env.is_empty()).then_some(base_env),
    }
}

/// Render the deterministic TypeScript generated source, byte-for-byte in field ordering.
pub fn render_provider_data_source(data: &[PiAiProviderInfo]) -> String {
    let mut source = "/** Generated from the installed pi-ai catalog. Run pnpm gen-provider-data; do not edit. */\n\n".to_owned()
        + "import type { BuiltinProvider } from '@earendil-works/pi-ai/providers/all'\n"
        + "import type { LlmConfigurableProvider } from '@deepseek-ai/dsh-llm'\n\n"
        + "type ProviderData = Pick<LlmConfigurableProvider, 'defaultBaseURL' | 'baseURLEnv'> & { env: readonly string[] }\n\n"
        + "/** Catalog endpoints and environment names; no credentials are evaluated at runtime. */\n"
        + "export const PROVIDER_DATA: Record<BuiltinProvider, ProviderData> & Partial<Record<string, ProviderData>> = {\n";
    for entry in data {
        let mut fields = vec![format!(
            "env: [{}]",
            entry
                .env
                .iter()
                .map(|value| quote_ts_string(value))
                .collect::<Vec<_>>()
                .join(", ")
        )];
        if let Some(url) = &entry.default_base_url {
            fields.push(format!("defaultBaseURL: {}", quote_ts_string(url)));
        }
        if let Some(base_env) = &entry.base_url_env {
            fields.push(format!(
                "baseURLEnv: [{}]",
                base_env
                    .iter()
                    .map(|value| quote_ts_string(value))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        source.push_str(&format!(
            "  {}: {{ {} }},\n",
            quote_ts_string(&entry.id),
            fields.join(", ")
        ));
    }
    source.push_str("}\n");
    source
}

/// Validate or write generated metadata, mirroring the script's stale-data contract.
pub fn sync_provider_data_file(
    path: &Path,
    data: &[PiAiProviderInfo],
    check: bool,
) -> Result<bool, String> {
    let source = render_provider_data_source(data);
    let current = match fs::read_to_string(path) {
        Ok(current) => Some(current),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.to_string()),
    };
    if current.as_deref() == Some(source.as_str()) {
        return Ok(false);
    }
    if check {
        return Err("Provider metadata is stale; run pnpm gen-provider-data".into());
    }
    fs::write(path, source).map_err(|error| error.to_string())?;
    Ok(true)
}

/// Validate that generated provider ids remain unique and in catalog order.
pub fn validate_provider_data(data: &[PiAiProviderInfo]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for entry in data {
        if entry.id.is_empty() || !seen.insert(entry.id.clone()) {
            return Err(format!(
                "duplicate or empty provider data id {:?}",
                entry.id
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_inserts_after_sequence_predecessor() {
        let mut names = vec!["A".to_owned(), "C".to_owned()];
        merge_resolver_names(&mut names, &["A".into(), "B".into(), "C".into()]);
        assert_eq!(names, vec!["A", "B", "C"]);
    }

    #[test]
    fn placeholders_are_uppercase_and_deduplicated() {
        assert_eq!(
            base_url_placeholders("https://{ACCOUNT_ID}.x/{ACCOUNT_ID}/{REGION_2}/{lower}"),
            vec!["ACCOUNT_ID", "REGION_2"]
        );
    }

    #[test]
    fn probe_uses_supplements_before_url_placeholders() {
        let probe = ProviderProbeData {
            id: "azure".into(),
            env: vec!["AZURE_OPENAI_API_KEY".into()],
            provider_base_url: Some("https://{AZURE_OPENAI_RESOURCE_NAME}.openai.azure.com".into()),
            model_base_urls: vec![],
        };
        let data = provider_data_from_probe(&probe);
        assert_eq!(
            data.base_url_env.unwrap(),
            vec!["AZURE_OPENAI_BASE_URL", "AZURE_OPENAI_RESOURCE_NAME"]
        );
        assert_eq!(data.default_base_url, None);
    }
}
