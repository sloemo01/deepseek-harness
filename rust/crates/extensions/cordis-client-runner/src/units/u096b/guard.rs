//! Browser dynamic-context guard decisions.
//!
//! The JavaScript compatibility backend uses this module at each proxied
//! operation. Keeping validation here makes the facade enforce one exact set of
//! teaching errors while the runtime backend owns actual service invocation.

use crate::units::u096c::runtime::{DynamicCordisSlotLedgerRow, DynamicGuardHooks};
use crate::units::u096c::wire::{CordisErrorDetails, DynamicCordisPackage};
use serde_json::Value;
use std::collections::HashSet;

/// Facade verbs beyond declared services (host CTX_VERBS twin).
pub const CTX_VERBS: &[&str] = &[
    "effect",
    "on",
    "once",
    "provide",
    "timeout",
    "interval",
    "setTimeout",
    "setInterval",
    "throttle",
    "debounce",
];

/// Timer verbs gated behind an explicit `timer` injection.
pub const TIMER_VERBS: &[&str] = &[
    "timeout",
    "interval",
    "setTimeout",
    "setInterval",
    "throttle",
    "debounce",
];

/// Guard rejection after it has been reported upstream.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct DynamicGuardRejection {
    pub message: String,
}

/// Environment needed to govern one package.
pub struct DynamicCordisGuard {
    /// The dispatched Package row.
    pub pkg: DynamicCordisPackage,
    /// Services declared by the returned plugin object.
    declared: HashSet<String>,
    /// Ledger sink owned by the runner.
    ledger: std::sync::Arc<std::sync::Mutex<Vec<DynamicCordisSlotLedgerRow>>>,
    /// Ownership, priority, and reporting hooks.
    hooks: DynamicGuardHooks,
}

impl DynamicCordisGuard {
    /// Construct a guard for one activation.
    pub fn new(
        pkg: DynamicCordisPackage,
        declared: impl IntoIterator<Item = impl Into<String>>,
        ledger: std::sync::Arc<std::sync::Mutex<Vec<DynamicCordisSlotLedgerRow>>>,
        hooks: DynamicGuardHooks,
    ) -> Self {
        Self {
            pkg,
            declared: declared.into_iter().map(Into::into).collect(),
            ledger,
            hooks,
        }
    }

    /// Whether a service was declared on the returned plugin object.
    pub fn declares(&self, service: &str) -> bool {
        self.declared.contains(service)
    }

    /// Validate direct `ctx.serviceName` access. `service_exists` is the real
    /// context's optional lookup result before any service value is proxied.
    pub fn access_service(
        &self,
        service: &str,
        service_exists: bool,
    ) -> Result<ServiceAccess, DynamicGuardRejection> {
        if !self.declared.contains(service) {
            if service_exists {
                return Err(self.reject(format!(
                    "service \"{service}\" is not declared by your plugin. Declare it on the plugin you return: {{ inject: ['{service}', …], apply(ctx) {{ … }} }} — a plain `function` has no declaration site, so use the object form. The runtime then parks the package if the provider unloads."
                )));
            }
            return Err(self.reject(format!(
                "dynamic ctx does not expose \"{service}\". Available: ctx.on / ctx.provide / timer helpers after injecting timer, and any service your returned plugin declared in inject (slots and theme are the usual UI seats). Framework internals are withheld by design."
            )));
        }
        if !service_exists {
            return Ok(ServiceAccess::MissingDeclaredService);
        }
        Ok(ServiceAccess::Allowed {
            seat: if service == "slots" {
                ServiceSeat::Slots
            } else if service == "theme" {
                ServiceSeat::Theme
            } else {
                ServiceSeat::Generic
            },
        })
    }

    /// Validate lazy facade verb access.
    pub fn access_verb(&self, verb: &str, timer_exists: bool) -> Result<(), DynamicGuardRejection> {
        if !CTX_VERBS.contains(&verb) {
            return Err(self.reject(format!(
                "dynamic ctx does not expose \"{verb}\". Available: ctx.on / ctx.provide / timer helpers after injecting timer, and any service your returned plugin declared in inject (slots and theme are the usual UI seats). Framework internals are withheld by design."
            )));
        }
        if TIMER_VERBS.contains(&verb) && !self.declared.contains("timer") {
            let exists = timer_exists;
            let _ = self.access_service("timer", exists)?;
        }
        Ok(())
    }

    /// Reject a service return that is itself a Cordis Context. Integrations
    /// call this for every synchronous or asynchronously resolved return.
    pub fn validate_service_return(
        &self,
        service: &str,
        returned_context: bool,
    ) -> Result<(), DynamicGuardRejection> {
        if returned_context {
            return Err(self.reject(format!(
                "service \"{service}\" returned a cordis Context, which the dynamic facade does not expose. Operate through your own plugin ctx and the services you declared — never another context."
            )));
        }
        Ok(())
    }

    /// Validate and rewrite a Slot or Factory registration. The backend calls
    /// this BEFORE seating the entry; on success it must perform the actual
    /// registration and then call [`Self::accepted_slot_registration`].
    pub fn prepare_slot_registration(
        &self,
        factory: bool,
        options: &Value,
        slot_kind: Option<&str>,
    ) -> Result<PreparedSlotRegistration, DynamicGuardRejection> {
        let Some(object) = options.as_object() else {
            return Err(self.reject(
                "slots.register(options, component) needs an options object with a `name`"
                    .to_owned(),
            ));
        };
        let mut rewritten = object.clone();
        let slot = match object.get("name") {
            Some(Value::String(name)) if !name.is_empty() => name.clone(),
            _ => {
                return Err(self.reject(format!(
                    "slots.{} options need a string `name`",
                    if factory {
                        "registerFactory"
                    } else {
                        "register"
                    }
                )));
            }
        };
        if factory {
            return Ok(PreparedSlotRegistration {
                rewritten_options: Value::Object(rewritten),
                ledger_slot: format!("factory:{slot}"),
                priority: None,
            });
        }
        if slot == "tool.view.cordis" {
            match object.get("key") {
                Some(Value::String(key)) if key == "self" => {}
                _ => {
                    return Err(self.reject(
                        "tool.view.cordis only accepts key \"self\"; the runtime binds it to this Package".to_owned(),
                    ));
                }
            }
            rewritten.insert(
                "key".to_owned(),
                Value::String(format!("{}.{}", self.pkg.plugin_id, self.pkg.package_id)),
            );
        }
        let mut priority = object.get("priority").and_then(Value::as_i64);
        if slot_kind != Some("chain") {
            let allocated = self.hooks.allocate_priority();
            priority = Some(allocated);
            rewritten.insert(
                "priority".to_owned(),
                Value::Number(serde_json::Number::from(allocated)),
            );
        }
        Ok(PreparedSlotRegistration {
            rewritten_options: Value::Object(rewritten),
            ledger_slot: slot,
            priority,
        })
    }

    /// Record an accepted registration and claim its component identity. This
    /// ordering matters: a rejected registration seats no entry and therefore
    /// must never enter the crash-attribution index.
    pub fn accepted_slot_registration(
        &self,
        prepared: PreparedSlotRegistration,
        component_token: u64,
    ) -> DynamicCordisSlotLedgerRow {
        let row = DynamicCordisSlotLedgerRow {
            slot: prepared.ledger_slot,
            priority: prepared.priority,
        };
        self.ledger
            .lock()
            .expect("dynamic slot ledger poisoned")
            .push(row.clone());
        self.hooks.claim(component_token);
        row
    }

    /// Validate a `theme.overrideTokens(source, tokens)` call and return the
    /// forced ownership source. The facade preserves the two-argument shape but
    /// replaces the source value unconditionally.
    pub fn prepare_theme_override(
        &self,
        source_is_object: bool,
        tokens_present: bool,
    ) -> Result<String, DynamicGuardRejection> {
        if !tokens_present && source_is_object {
            return Err(self.reject(
                "theme.overrideTokens(source, tokens) takes two arguments; source is replaced with your package id, so pass any string first and the token map second: overrideTokens('mine', { '--dsw-alias-…': { light: '…', dark: '…' } })".to_owned(),
            ));
        }
        Ok(format!("{}.{}", self.pkg.plugin_id, self.pkg.package_id))
    }

    /// Validate assignment through the read-only facade.
    pub fn reject_assignment(&self, property: &str) -> DynamicGuardRejection {
        self.reject(format!(
            "dynamic ctx is read-only; cannot assign \"{property}\""
        ))
    }

    /// Whether `prop in ctx` would be true in the JavaScript proxy.
    pub fn has_property(&self, property: &str) -> bool {
        if property == "get" {
            return true;
        }
        if CTX_VERBS.contains(&property) {
            return !TIMER_VERBS.contains(&property) || self.declared.contains("timer");
        }
        self.declared.contains(property)
    }

    fn reject(&self, message: String) -> DynamicGuardRejection {
        self.hooks
            .report_failure(CordisErrorDetails::new(message.clone()));
        DynamicGuardRejection { message }
    }
}

/// Result of direct service access validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceAccess {
    /// Declared service exists and can be proxied through the indicated seat.
    Allowed { seat: ServiceSeat },
    /// Declared service is currently absent; optional lookup returns absence.
    MissingDeclaredService,
}

/// Seats with extra governance beyond the generic Context-return denial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceSeat {
    Generic,
    Slots,
    Theme,
}

/// Rewritten registration options plus the ledger row fields.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedSlotRegistration {
    pub rewritten_options: Value,
    pub ledger_slot: String,
    pub priority: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u096c::wire::{
        CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
    };
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn guard(
        declared: &[&str],
    ) -> (
        DynamicCordisGuard,
        Arc<Mutex<Vec<DynamicCordisSlotLedgerRow>>>,
        Arc<Mutex<Vec<String>>>,
    ) {
        let ledger = Arc::new(Mutex::new(vec![]));
        let reports = Arc::new(Mutex::new(vec![]));
        let report_clone = reports.clone();
        let guard = DynamicCordisGuard::new(
            DynamicCordisPackage {
                plugin_id: CordisDynamicPluginId::new("p"),
                package_id: CordisDynamicPackageId::new("pkg"),
                plugin_run_id: CordisDynamicPluginRunId::new("run"),
                name: "demo".to_owned(),
            },
            declared.iter().copied(),
            ledger.clone(),
            DynamicGuardHooks::new(
                Arc::new(|_| {}),
                Arc::new(|| -1),
                Arc::new(move |failure| report_clone.lock().unwrap().push(failure.message)),
            ),
        );
        (guard, ledger, reports)
    }

    #[test]
    fn undeclared_service_teaches_inject_object_form() {
        let (guard, _, reports) = guard(&[]);
        let error = guard.access_service("slots", true).unwrap_err();
        assert!(
            error
                .message
                .contains("Declare it on the plugin you return")
        );
        assert_eq!(reports.lock().unwrap().len(), 1);
    }

    #[test]
    fn keyed_cordis_tool_view_is_bound_to_package() {
        let (guard, _, _) = guard(&["slots"]);
        let prepared = guard
            .prepare_slot_registration(
                false,
                &json!({"name":"tool.view.cordis","key":"self"}),
                None,
            )
            .unwrap();
        assert_eq!(prepared.rewritten_options["key"], "p.pkg");
        assert!(prepared.priority.is_some());
    }

    #[test]
    fn chain_slots_keep_election_priority() {
        let (guard, _, _) = guard(&["slots"]);
        let prepared = guard
            .prepare_slot_registration(false, &json!({"name":"x","priority":4}), Some("chain"))
            .unwrap();
        assert_eq!(prepared.priority, Some(4));
        assert!(
            !prepared
                .rewritten_options
                .as_object()
                .unwrap()
                .contains_key("priority")
                || prepared.rewritten_options["priority"] == 4
        );
    }

    #[test]
    fn theme_source_is_forced() {
        let (guard, _, _) = guard(&["theme"]);
        assert_eq!(guard.prepare_theme_override(false, true).unwrap(), "p.pkg");
        assert!(guard.prepare_theme_override(true, false).is_err());
    }
}
