//! Configuration-free snapshots captured before a failed startup disposes its plugins.
//!
//! Mirrors `packages/boot/app-boot/src/startup-diagnostics.ts`. The oracle
//! reads live Loader entries, fiber state, and the reflect service store out of
//! the running Cordis context. The native port implements the reduction logic —
//! state naming, missing-inject filtering, inactive-first ordering, the 256-row
//! bounds, and provider visibility — over snapshot inputs the runtime supplies,
//! so capture never touches plugin config, service values, or logger arguments.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Loader fiber states, numbered as in Cordis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FiberState {
    Pending,
    Loading,
    Active,
    Failed,
    Disposed,
    Unloading,
}

/// Plugin lifecycle states as reported in the diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartupPluginLifecycle {
    Disabled,
    Active,
    Pending,
    Failed,
    Disposed,
    Loading,
    Unloading,
}

fn state_name(state: FiberState) -> StartupPluginLifecycle {
    match state {
        FiberState::Pending => StartupPluginLifecycle::Pending,
        FiberState::Loading => StartupPluginLifecycle::Loading,
        FiberState::Active => StartupPluginLifecycle::Active,
        FiberState::Failed => StartupPluginLifecycle::Failed,
        FiberState::Disposed => StartupPluginLifecycle::Disposed,
        FiberState::Unloading => StartupPluginLifecycle::Unloading,
    }
}

/// One configured entry at the time startup failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupPluginState {
    pub id: String,
    pub module: String,
    pub version: String,
    pub state: StartupPluginLifecycle,
    /// Loader source URL; individual overlay ownership may be unavailable.
    pub source: String,
    pub missing: Vec<String>,
}

/// Observed registrations for one service missing from a consumer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupServiceState {
    pub consumer: String,
    pub service: String,
    /// Empty means no registration was observed, not that no configured plugin can provide it.
    pub providers: Vec<StartupServiceProvider>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupServiceProvider {
    pub entry: String,
    pub state: String,
    pub visibility: ServiceVisibility,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceVisibility {
    SameScope,
    OtherScope,
}

/// Bounded startup state without plugin config, service values, or logger arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupCompositionDiagnostic {
    pub plugins: Vec<StartupPluginState>,
    pub services: Vec<StartupServiceState>,
    #[serde(rename = "omittedPlugins")]
    pub omitted_plugins: usize,
    #[serde(rename = "omittedServices")]
    pub omitted_services: usize,
}

/// Snapshot of one Loader entry, as read by the runtime before teardown.
///
/// `disabled` is `Err` when the entry's disabled expression failed to evaluate;
/// the activation diagnostic owns that error and the state degrades to
/// `failed`, matching the oracle.
#[derive(Debug, Clone)]
pub struct EntrySnapshot {
    pub id: String,
    /// `options.name`, the plugin module specifier.
    pub module: String,
    pub disabled: Result<bool, ()>,
    pub fiber: Option<FiberSnapshot>,
    /// Loader source URL (`baseUrl` of the owning tree context).
    pub source: Option<String>,
    /// Version resolved from package metadata when available.
    pub version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FiberSnapshot {
    pub state: FiberState,
    /// Declared inject names paired with whether the fiber's context currently
    /// resolves each one (`true` means the service is missing).
    pub missing_inject: Vec<String>,
}

/// One observed service registration in the reflect store.
#[derive(Debug, Clone)]
pub struct ServiceRegistration {
    /// Service name the registration provides.
    pub name: String,
    /// Entry id of the providing fiber, when known.
    pub entry: Option<String>,
    pub state: FiberState,
    /// Whether the registration's isolation scope key matches the consumer's.
    pub same_scope: bool,
}

/// Compute one entry's diagnostic state, mirroring `pluginState`.
pub fn plugin_state(entry: &EntrySnapshot) -> StartupPluginState {
    let state = match entry.disabled {
        Ok(true) => StartupPluginLifecycle::Disabled,
        Ok(false) => match &entry.fiber {
            None => StartupPluginLifecycle::Failed,
            Some(fiber) => state_name(fiber.state),
        },
        // The activation diagnostic owns the disabled-expression error.
        Err(()) => StartupPluginLifecycle::Failed,
    };
    let missing = if state == StartupPluginLifecycle::Pending {
        entry
            .fiber
            .as_ref()
            .map(|fiber| fiber.missing_inject.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    StartupPluginState {
        id: entry.id.clone(),
        module: entry.module.clone(),
        version: entry
            .version
            .clone()
            .unwrap_or_else(|| "unknown".to_owned()),
        state,
        source: entry.source.clone().unwrap_or_else(|| "unknown".to_owned()),
        missing,
    }
}

/// Capture Loader state and registered service ownership before teardown.
/// Providers that never registered cannot be inferred from their package names.
///
/// * `entries` — live Loader entry snapshots in tree order.
/// * `registrations` — observed service registrations in the reflect store.
/// * `consumer_scope` — resolves whether a registration is visible in the
///   consumer fiber's isolation scope for one missing service. The oracle reads
///   `fiber.ctx[Context.isolate][service]` per consumer; the runtime supplies
///   the comparison because scope keys are opaque symbols.
///
/// Returns at most 256 plugin rows and 256 missing-service observations, with
/// omission counts.
pub fn capture_startup_composition(
    entries: &[EntrySnapshot],
    registrations: &[ServiceRegistration],
    consumer_scope: &dyn Fn(usize, &str) -> Option<bool>,
) -> StartupCompositionDiagnostic {
    let mut rows: Vec<StartupPluginState> = entries.iter().map(plugin_state).collect();
    // Inactive rows precede healthy rows so bounded reports retain the failure context.
    rows.sort_by_key(|row| row.state == StartupPluginLifecycle::Active);
    // The oracle iterates rows in sorted order while reading fibers in entry
    // order; rebuild the paired view the same way.
    let mut paired: Vec<(&EntrySnapshot, StartupPluginState)> = Vec::new();
    for row in &rows {
        if let Some(entry) = entries.iter().find(|entry| entry.id == row.id) {
            paired.push((entry, row.clone()));
        }
    }
    let mut services: Vec<StartupServiceState> = Vec::new();
    let mut omitted_services = 0usize;
    for (position, (entry, state)) in paired.iter().enumerate() {
        if entry.fiber.is_none() {
            continue;
        }
        for service in &state.missing {
            if services.len() == 256 {
                omitted_services += 1;
                continue;
            }
            let same_scope = consumer_scope(position, service);
            let mut providers = Vec::new();
            for registration in registrations {
                if registration.name != *service {
                    continue;
                }
                let visibility = match (same_scope, registration.same_scope) {
                    (Some(scope), registration_scope) if scope == registration_scope => {
                        ServiceVisibility::SameScope
                    }
                    _ => ServiceVisibility::OtherScope,
                };
                providers.push(StartupServiceProvider {
                    entry: registration
                        .entry
                        .clone()
                        .unwrap_or_else(|| "unknown".to_owned()),
                    state: format!("{:?}", state_name(registration.state)).to_lowercase(),
                    visibility,
                });
            }
            services.push(StartupServiceState {
                consumer: state.id.clone(),
                service: service.clone(),
                providers,
            });
        }
    }
    let omitted_plugins = rows.len().saturating_sub(256);
    StartupCompositionDiagnostic {
        plugins: rows.into_iter().take(256).collect(),
        services,
        omitted_plugins,
        omitted_services,
    }
}

/// Serialize the diagnostic with the oracle's camelCase field names.
pub fn diagnostic_to_json(diagnostic: &StartupCompositionDiagnostic) -> serde_json::Value {
    serde_json::to_value(diagnostic).unwrap_or(serde_json::Value::Null)
}

/// Helper for tests and integrations: fiber state names in lowercase form.
pub fn fiber_state_name(state: FiberState) -> &'static str {
    match state {
        FiberState::Pending => "pending",
        FiberState::Loading => "loading",
        FiberState::Active => "active",
        FiberState::Failed => "failed",
        FiberState::Disposed => "disposed",
        FiberState::Unloading => "unloading",
    }
}

/// Convenience map type for scope comparisons supplied by integrations.
pub type ScopeVisibilityMap = BTreeMap<(usize, String), bool>;

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, state: FiberState, missing: Vec<String>) -> EntrySnapshot {
        EntrySnapshot {
            id: id.into(),
            module: format!("module-{id}"),
            disabled: Ok(false),
            fiber: Some(FiberSnapshot {
                state,
                missing_inject: missing,
            }),
            source: Some("file:///tree/cordis.yml".into()),
            version: Some("1.0.0".into()),
        }
    }

    #[test]
    fn inactive_rows_precede_active_rows() {
        let entries = vec![
            entry("healthy", FiberState::Active, vec![]),
            entry("stuck", FiberState::Pending, vec!["svc".into()]),
        ];
        let diagnostic = capture_startup_composition(&entries, &[], &|_, _| Some(true));
        assert_eq!(diagnostic.plugins[0].id, "stuck");
        assert_eq!(diagnostic.plugins[1].id, "healthy");
        assert_eq!(diagnostic.services.len(), 1);
        assert_eq!(diagnostic.services[0].service, "svc");
        assert!(diagnostic.services[0].providers.is_empty());
    }

    #[test]
    fn disabled_entries_report_disabled() {
        let mut row = entry("off", FiberState::Pending, vec![]);
        row.disabled = Ok(true);
        let diagnostic = capture_startup_composition(&[row], &[], &|_, _| Some(true));
        assert_eq!(
            diagnostic.plugins[0].state,
            StartupPluginLifecycle::Disabled
        );
    }

    #[test]
    fn disabled_expression_failure_reports_failed() {
        let mut row = entry("bad", FiberState::Active, vec![]);
        row.disabled = Err(());
        let diagnostic = capture_startup_composition(&[row], &[], &|_, _| Some(true));
        assert_eq!(diagnostic.plugins[0].state, StartupPluginLifecycle::Failed);
    }

    #[test]
    fn providers_carry_visibility_and_state() {
        let entries = vec![entry("consumer", FiberState::Pending, vec!["svc".into()])];
        let registrations = vec![ServiceRegistration {
            name: "svc".into(),
            entry: Some("provider".into()),
            state: FiberState::Active,
            same_scope: false,
        }];
        let diagnostic = capture_startup_composition(&entries, &registrations, &|_, _| Some(true));
        assert_eq!(diagnostic.services[0].providers.len(), 1);
        assert_eq!(
            diagnostic.services[0].providers[0].visibility,
            ServiceVisibility::OtherScope
        );
        assert_eq!(diagnostic.services[0].providers[0].entry, "provider");
    }
}
