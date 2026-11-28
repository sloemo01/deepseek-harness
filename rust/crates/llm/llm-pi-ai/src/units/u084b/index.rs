//! Plugin-level pure facts for pi-ai route registration and directories.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use dsh_llm_llm::units::u085a::LlmConfigurableProvider;

use crate::units::u084c::pi::PiProvider;
use crate::units::u084c::provider_data::provider_defaults_of;

use super::config::ResolvedPiAiProviderProfile;

pub const NAME: &str = "llm-pi-ai";
pub const INJECT: [&str; 1] = ["llm"];

/// Registration facts captured per route. Sorted by provider so settings
/// documents that merely reorder keys do not look like a route change; display
/// name and retry policy ride along because both are registration-visible.
pub fn registration_facts(profiles: &IndexMap<String, ResolvedPiAiProviderProfile>) -> Value {
    let mut rows: Vec<_> = profiles
        .iter()
        .map(|(provider, profile)| {
            json!({
                "provider": provider,
                "displayName": profile.display_name,
                "retryPolicy": serde_json::to_value(&profile.retry_policy).unwrap_or(Value::Null),
            })
        })
        .collect();
    rows.sort_by(|left, right| {
        left.get("provider")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .cmp(
                right
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )
    });
    Value::Array(rows)
}

/// Catalog membership lookup supplied by integration. The lane owns no
/// installed pi-ai catalog registry, so callers pass exact slices from it.
pub struct PiAiCatalogMembership<'a> {
    pub provider_ids: &'a [String],
    pub provider: &'a dyn Fn(&str) -> Option<PiProvider>,
}

fn declare_entry(
    entries: &mut IndexMap<String, LlmConfigurableProvider>,
    catalog: &PiAiCatalogMembership<'_>,
    provider: &str,
    display_name: &str,
    settings_ns: &str,
    error: Option<&str>,
) {
    let installed = (catalog.provider)(provider);
    let defaults = installed.as_ref().map(provider_defaults_of);
    entries.insert(
        provider.to_owned(),
        LlmConfigurableProvider {
            provider: provider.to_owned(),
            display_name: display_name.to_owned(),
            settings_ns: settings_ns.to_owned(),
            settings_path: vec!["providers".into(), provider.to_owned()],
            declared: Some(installed.is_none()),
            default_base_url: defaults
                .as_ref()
                .and_then(|defaults| defaults.default_base_url.clone()),
            base_url_env: defaults
                .as_ref()
                .and_then(|defaults| defaults.base_url_env.clone()),
            native_auth: defaults
                .as_ref()
                .and_then(|defaults| defaults.native_auth.clone()),
            error: error.map(str::to_owned),
        },
    );
}

/// Configurable-provider directory: every installed catalog route, then every
/// route current profiles declare, with profile values replacing catalog display
/// names and catalog diagnostics attached. Catalog order is retained and
/// declared routes appear last in profile insertion order.
pub fn directory_entries_with_catalog(
    profiles: &IndexMap<String, ResolvedPiAiProviderProfile>,
    settings_ns: &str,
    catalog: &PiAiCatalogMembership<'_>,
) -> Vec<LlmConfigurableProvider> {
    let mut entries = IndexMap::new();
    for provider in catalog.provider_ids {
        declare_entry(&mut entries, catalog, provider, provider, settings_ns, None);
    }
    for (provider, profile) in profiles {
        declare_entry(
            &mut entries,
            catalog,
            provider,
            &profile.display_name,
            settings_ns,
            profile.catalog_error.as_deref(),
        );
    }
    entries.into_values().collect()
}

/// Directory entries against the installed catalog, matching the oracle's
/// `directoryEntries`: every served catalog route in catalog order, then every
/// route the current profiles declare. Lookups convert per provider on demand
/// rather than caching converted providers, so directory rendering never
/// duplicates the snapshot's model data.
pub fn directory_entries(
    profiles: &IndexMap<String, ResolvedPiAiProviderProfile>,
    settings_ns: &str,
) -> Vec<LlmConfigurableProvider> {
    let provider_ids = crate::units::u084a::model::catalog_provider_ids();
    // Directory rendering reads only endpoint and auth facts, so the lookup
    // converts the provider descriptor without its models: copying every
    // cataloged model per render would multiply the snapshot's live footprint
    // for data no consumer of this surface reads.
    let lookup = |route: &str| {
        crate::units::u084a::model::catalog_provider(route)
            .map(crate::units::u084c::provider::pi_provider_descriptor_from_catalog)
    };
    directory_entries_with_catalog(
        profiles,
        settings_ns,
        &PiAiCatalogMembership {
            provider_ids: &provider_ids,
            provider: &lookup,
        },
    )
}

/// Wire form of the registration facts used for route-change comparison.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiRegistrationFact {
    pub provider: String,
    pub display_name: String,
    pub retry_policy: Value,
}

/// Convert facts into typed rows when an owner needs stable comparison.
pub fn typed_registration_facts(
    profiles: &IndexMap<String, ResolvedPiAiProviderProfile>,
) -> Vec<PiAiRegistrationFact> {
    let mut rows: Vec<_> = profiles
        .iter()
        .map(|(provider, profile)| PiAiRegistrationFact {
            provider: provider.clone(),
            display_name: profile.display_name.clone(),
            retry_policy: serde_json::to_value(&profile.retry_policy).unwrap_or(Value::Null),
        })
        .collect();
    rows.sort_by(|left, right| left.provider.cmp(&right.provider));
    rows
}

#[cfg(test)]
mod tests {
    use crate::units::u084b::config::resolve_retry_policy_exact;
    use indexmap::IndexMap;

    use super::*;

    fn profile(name: &str) -> ResolvedPiAiProviderProfile {
        ResolvedPiAiProviderProfile {
            provider: "p".into(),
            display_name: name.into(),
            api_key_env: None,
            api: None,
            base_url: None,
            compat: None,
            default_context_window: 1,
            default_max_tokens: 1,
            default_input: vec!["text".into()],
            headers: None,
            reasoning: None,
            thinking_budgets: None,
            cache_retention: None,
            transport: None,
            timeout_ms: None,
            websocket_connect_timeout_ms: None,
            stream_idle_timeout_ms: 1.0,
            max_request_image_bytes: 1,
            max_request_images: 1,
            image_offload_count_quantum: 1,
            request_image_budget_count: 1,
            request_image_pixel_budget: 1,
            request_image_max_dimension: None,
            max_image_bytes: None,
            retry_policy: resolve_retry_policy_exact(None, "retry").unwrap(),
            pi_provider: None,
            catalog_error: None,
            model_errors: IndexMap::new(),
            configured_max_tokens: IndexMap::new(),
        }
    }

    #[test]
    fn facts_sort_by_provider_and_include_retry_policy() {
        let mut profiles = IndexMap::new();
        profiles.insert("z".to_owned(), profile("Z"));
        profiles.insert("a".to_owned(), profile("A"));
        let rows = typed_registration_facts(&profiles);
        assert_eq!(rows[0].provider, "a");
        assert!(rows[0].retry_policy.is_object());
    }

    #[test]
    fn directory_lists_catalog_routes_in_order_then_declared_routes() {
        let mut profiles = IndexMap::new();
        profiles.insert("custom".to_owned(), profile("Custom"));
        let entries = directory_entries(&profiles, "llm-pi-ai");
        let served = crate::units::u084a::model::catalog_provider_ids();
        assert_eq!(entries.len(), served.len() + 1);
        assert_eq!(entries[0].provider, served[0]);
        assert_eq!(entries[0].declared, Some(false));
        let custom = entries.last().unwrap();
        assert_eq!(custom.provider, "custom");
        assert_eq!(custom.declared, Some(true));
        assert_eq!(custom.settings_path, vec!["providers", "custom"]);
        // Catalog routes carry their generated endpoint and native-auth facts.
        let deepseek = entries
            .iter()
            .find(|entry| entry.provider == "deepseek")
            .unwrap();
        assert_eq!(
            deepseek.default_base_url.as_deref(),
            Some("https://api.deepseek.com")
        );
        assert_eq!(
            deepseek.native_auth.as_ref().unwrap().env,
            vec!["DEEPSEEK_API_KEY"]
        );
    }

    #[test]
    fn directory_profile_display_names_and_errors_replace_catalog_rows() {
        let mut profiles = IndexMap::new();
        let mut renamed = profile("Renamed");
        renamed.provider = "deepseek".into();
        renamed.catalog_error = Some("drift".into());
        profiles.insert("deepseek".to_owned(), renamed);
        let entries = directory_entries(&profiles, "llm-pi-ai");
        let served = crate::units::u084a::model::catalog_provider_ids();
        assert_eq!(entries.len(), served.len());
        let deepseek = entries
            .iter()
            .find(|entry| entry.provider == "deepseek")
            .unwrap();
        assert_eq!(deepseek.display_name, "Renamed");
        assert_eq!(deepseek.error.as_deref(), Some("drift"));
        assert_eq!(deepseek.declared, Some(false));
    }
}
