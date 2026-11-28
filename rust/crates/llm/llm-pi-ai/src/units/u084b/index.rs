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

use std::sync::{Arc, Mutex};

use dsh_llm_llm::units::u085b::types as canonical_types;
use dsh_llm_llm::units::u085c::error::LlmError;
use dsh_llm_llm::units::u085c::runtime::{
    AdapterRegistrationHandle, DirectoryRegistrationHandle, DiscoveryRegistrationHandle,
    LlmRuntime, ModelDiscoveryFn,
};

fn canonical_directory_entries(
    entries: &[LlmConfigurableProvider],
) -> Result<Vec<canonical_types::LlmConfigurableProvider>, LlmError> {
    entries
        .iter()
        .map(|entry| {
            serde_json::to_value(entry)
                .ok()
                .and_then(|value| serde_json::from_value(value).ok())
                .ok_or_else(|| {
                    LlmError::new(
                        "llm-pi-ai: configurable-provider metadata could not enter the canonical LLM plane",
                        "INVALID_ADAPTER_STATE",
                    )
                })
        })
        .collect()
}

struct LifecycleState {
    registration: Option<AdapterRegistrationHandle>,
    registered_facts: Option<Value>,
    directory: Option<DirectoryRegistrationHandle>,
    directory_facts: Option<Value>,
    discovery: Option<DiscoveryRegistrationHandle>,
}

/// The pi-ai plugin lifecycle the oracle `apply` owns: dynamic route
/// registration, configurable-provider directory replacement, and model
/// discovery registration, all captured-at-registration facts compared
/// structurally so a volatile settings update that changes nothing moves
/// nothing. Disposal is owned by the registration handles: dropping this
/// controller withdraws routes, directory entries, and discovery together.
///
/// Contract decision: the settings document watch (`loader/volatile-update`)
/// and the credentials/authorization service wiring belong to the composing
/// host, because the settings plane is owned outside this crate; the host
/// calls [`PiAiLifecycle::volatile_update`] with the freshly resolved profiles
/// exactly as the oracle's listener does. Everything the oracle decides
/// inside that listener — atomic replacement ordering, dormant bare-mount
/// posture, fail-loud conflict logging — is decided here.
pub struct PiAiLifecycle {
    runtime: Arc<LlmRuntime>,
    settings_ns: String,
    adapter: Arc<dyn dsh_llm_llm::units::u085c::runtime::LlmAdapter>,
    state: Mutex<LifecycleState>,
    log_error: Box<dyn Fn(&str) + Send + Sync>,
}

impl PiAiLifecycle {
    /// Mount the lifecycle: discovery is offered from this moment, independent
    /// of the route set, exactly as the oracle registers it before any profile
    /// exists. Pass `None` only for a composition that exposes no
    /// configuration surface.
    pub fn new(
        runtime: Arc<LlmRuntime>,
        settings_ns: impl Into<String>,
        adapter: Arc<dyn dsh_llm_llm::units::u085c::runtime::LlmAdapter>,
        discovery: Option<ModelDiscoveryFn>,
        log_error: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Result<Self, LlmError> {
        let settings_ns = settings_ns.into();
        let discovery = match discovery {
            Some(discover) => Some(runtime.register_model_discovery(&settings_ns, discover)?),
            None => None,
        };
        Ok(Self {
            runtime,
            settings_ns,
            adapter,
            state: Mutex::new(LifecycleState {
                registration: None,
                registered_facts: None,
                directory: None,
                directory_facts: None,
                discovery,
            }),
            log_error,
        })
    }

    /// Reconcile registrations with the current resolved profiles. A conflict
    /// (a route another adapter family owns) fails before anything moves, so
    /// the previous routes keep serving and the facts only advance once the
    /// registry actually holds the new set — returning to a working
    /// configuration always re-applies.
    pub fn refresh(
        &self,
        profiles: &IndexMap<String, ResolvedPiAiProviderProfile>,
        catalog: &PiAiCatalogMembership<'_>,
    ) -> Result<(), LlmError> {
        let mut state = self.state.lock().expect("pi-ai lifecycle poisoned");
        let facts = registration_facts(profiles);
        if state.registered_facts.as_ref() != Some(&facts) {
            let routes: Vec<String> = profiles.keys().cloned().collect();
            match state.registration.as_ref() {
                None => {
                    // Dormant bare mount: nothing registers until a section
                    // supplies profiles, and an empty section keeps it that way.
                    if !routes.is_empty() {
                        state.registration = Some(
                            self.runtime
                                .register_adapter(&routes, self.adapter.clone())?,
                        );
                    }
                }
                Some(registration) => registration.replace(&routes)?,
            }
            state.registered_facts = Some(facts);
        }
        let entries = canonical_directory_entries(&directory_entries_with_catalog(
            profiles,
            &self.settings_ns,
            catalog,
        ))?;
        let facts = serde_json::to_value(&entries).unwrap_or(Value::Null);
        if state.directory_facts.as_ref() != Some(&facts) {
            if entries.is_empty() {
                // No catalog integration and no profiles: nothing configurable
                // remains, so a live directory withdraws rather than failing
                // the runtime's non-empty registration contract.
                state.directory = None;
            } else {
                match state.directory.as_ref() {
                    None => {
                        state.directory =
                            Some(self.runtime.register_configurable_providers(&entries)?)
                    }
                    Some(directory) => directory.replace(&entries)?,
                }
            }
            state.directory_facts = Some(facts);
        }
        Ok(())
    }

    /// The settings volatile-update entry point. Conflicts are diagnostics,
    /// not fatal: the previous configuration keeps serving while the human
    /// fixes the document, mirroring the oracle listener's exact pair of log
    /// lines.
    pub fn volatile_update(
        &self,
        profiles: &IndexMap<String, ResolvedPiAiProviderProfile>,
        catalog: &PiAiCatalogMembership<'_>,
    ) {
        if let Err(error) = self.refresh(profiles, catalog) {
            (self.log_error)("llm-pi-ai: configuration conflicts with an existing provider route");
            (self.log_error)(&error.to_string());
        }
    }

    /// Routes currently registered through this lifecycle, for diagnostics.
    pub fn is_registered(&self) -> bool {
        self.state
            .lock()
            .expect("pi-ai lifecycle poisoned")
            .registration
            .is_some()
    }

    /// Whether endpoint interrogation is currently offered, for diagnostics.
    pub fn is_discovery_registered(&self) -> bool {
        self.state
            .lock()
            .expect("pi-ai lifecycle poisoned")
            .discovery
            .is_some()
    }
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

    use dsh_llm_llm::units::u085b::types::{FinishReason, GenerateOptions, StreamChunk};
    use dsh_llm_llm::units::u085c::runtime::{
        LlmAdapter as CanonicalAdapter, LlmRuntime, LlmStream,
    };
    use dsh_prelude::async_trait;
    use std::sync::Arc;

    struct DummyCanonicalAdapter;

    #[async_trait]
    impl CanonicalAdapter for DummyCanonicalAdapter {
        fn stream(&self, _options: GenerateOptions) -> LlmStream {
            Box::pin(futures::stream::iter(vec![Ok(StreamChunk::Finish {
                reason: FinishReason::Stop,
                replay_state: None,
            })]))
        }
    }

    fn lifecycle(
        runtime: &Arc<LlmRuntime>,
        log: Vec<String>,
    ) -> (PiAiLifecycle, Arc<std::sync::Mutex<Vec<String>>>) {
        let lines = Arc::new(std::sync::Mutex::new(log));
        let writer = lines.clone();
        let lifecycle = PiAiLifecycle::new(
            runtime.clone(),
            "llm-pi-ai",
            Arc::new(DummyCanonicalAdapter),
            None,
            Box::new(move |line| {
                writer.lock().expect("log poisoned").push(line.to_owned());
            }),
        )
        .unwrap();
        (lifecycle, lines)
    }

    fn no_catalog() -> PiAiCatalogMembership<'static> {
        PiAiCatalogMembership {
            provider_ids: &[],
            provider: &|_| None,
        }
    }

    fn runtime() -> Arc<LlmRuntime> {
        Arc::new(LlmRuntime::new())
    }

    #[test]
    fn dormant_bare_mount_registers_nothing_until_profiles_arrive() {
        let runtime = runtime();
        let (lifecycle, _) = lifecycle(&runtime, Vec::new());
        let empty = IndexMap::new();
        lifecycle.volatile_update(&empty, &no_catalog());
        assert!(!lifecycle.is_registered());
        assert!(runtime.list_providers().is_empty());
        let mut profiles = IndexMap::new();
        profiles.insert("custom".to_owned(), profile("Custom"));
        lifecycle.volatile_update(&profiles, &no_catalog());
        assert!(lifecycle.is_registered());
        assert_eq!(runtime.list_providers()[0].id, "custom");
    }

    #[test]
    fn unchanged_facts_do_not_re_register() {
        let runtime = runtime();
        let (lifecycle, _) = lifecycle(&runtime, Vec::new());
        let mut profiles = IndexMap::new();
        profiles.insert("custom".to_owned(), profile("Custom"));
        lifecycle.volatile_update(&profiles, &no_catalog());
        let before = runtime.list_providers();
        lifecycle.volatile_update(&profiles, &no_catalog());
        assert_eq!(before.len(), runtime.list_providers().len());
    }

    #[test]
    fn conflicting_route_keeps_previous_serving_and_recovers() {
        let runtime = runtime();
        let blocker = runtime
            .register_adapter(&["taken".to_owned()], Arc::new(DummyCanonicalAdapter))
            .unwrap();
        let (lifecycle, lines) = lifecycle(&runtime, Vec::new());
        let mut profiles = IndexMap::new();
        profiles.insert("taken".to_owned(), profile("Taken"));
        lifecycle.volatile_update(&profiles, &no_catalog());
        assert!(!lifecycle.is_registered());
        assert!(
            lines
                .lock()
                .expect("log poisoned")
                .iter()
                .any(|line| line.contains("configuration conflicts"))
        );
        drop(blocker);
        lifecycle.volatile_update(&profiles, &no_catalog());
        assert!(lifecycle.is_registered());
        assert_eq!(runtime.list_providers()[0].id, "taken");
    }

    #[test]
    fn disposal_withdraws_routes_and_directory() {
        let runtime = runtime();
        {
            let (lifecycle, _) = lifecycle(&runtime, Vec::new());
            let mut profiles = IndexMap::new();
            profiles.insert("custom".to_owned(), profile("Custom"));
            lifecycle.volatile_update(&profiles, &no_catalog());
            assert_eq!(runtime.list_providers().len(), 1);
        }
        assert!(runtime.list_providers().is_empty());
        assert!(runtime.list_configurable_providers().is_empty());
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
