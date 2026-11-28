//! Native service base helpers ported from `vendor/cordis/src/service.ts`.
//!
//! JavaScript services are mutable objects whose constructor may return a proxy
//! callable. Rust services are ordinary typed values; this module preserves the
//! registration contract, metadata symbols, extension helper and intercept merge
//! ordering with explicit handles instead of constructor side effects.

use super::reflect::{AvailabilityCheck, ReflectError, ReflectService, ServiceValue, locate};
use super::utils::{CallableService, Tracker, create_callable, merge_intercept_values, symbols};
use crate::units::u097a::{Context, Disposable};
use crate::units::u097b::registry::PluginFiber;
use dsh_prelude::serde_json::Value;
use std::sync::Arc;

/// Stable service metadata keys corresponding to upstream static symbols.
pub mod service_symbols {
    pub use crate::units::u097b::utils::symbols::{
        CHECK, EXTEND, INIT, INVOKE, MERGE_INTERCEPT, METADATA, RESOLVE_INTERCEPT, TRACKER,
    };
}

/// Metadata attached to every registered native service.
#[derive(Debug, Clone)]
pub struct ServiceMetadata {
    pub name: String,
    pub tracker: Tracker,
}

impl ServiceMetadata {
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            tracker: Tracker {
                associate: Some(name.clone()),
                property: Some("ctx".into()),
                no_shadow: false,
            },
            name,
        }
    }
}

/// Handle returned after registering a service. Dropping the handle does not
/// unregister the service; disposal is intentionally effect-owned as upstream.
pub struct ServiceRegistration<T: ?Sized> {
    pub name: String,
    pub ctx: Context,
    pub fiber: PluginFiber,
    pub value: Arc<T>,
    pub metadata: ServiceMetadata,
    pub dispose: Disposable,
}

impl<T: ?Sized> Clone for ServiceRegistration<T> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            ctx: self.ctx.clone(),
            fiber: self.fiber.clone(),
            value: self.value.clone(),
            metadata: self.metadata.clone(),
            dispose: self.dispose.clone(),
        }
    }
}

/// Register `service` under `name` in the reflection store.
///
/// This is the Rust equivalent of `super(ctx, name)` in a `Service` subclass:
/// registration happens immediately and cleanup is owned by the fiber.
pub fn register_service<T>(
    reflect: &ReflectService,
    fiber: &PluginFiber,
    name: impl Into<String>,
    service: Arc<T>,
    check: Option<AvailabilityCheck>,
) -> Result<ServiceRegistration<T>, ReflectError>
where
    T: Send + Sync + 'static,
{
    let name = name.into();
    let value: ServiceValue = service.clone();
    let dispose = reflect.provide(fiber, name.clone(), Some(value), check)?;
    Ok(ServiceRegistration {
        metadata: ServiceMetadata::new(name.clone()),
        name,
        ctx: fiber.ctx(),
        fiber: fiber.clone(),
        value: service,
        dispose,
    })
}

/// Create a callable service object and register it. `[Service.invoke]` in
/// JavaScript becomes the explicit `invoke` closure in Rust.
pub fn register_callable_service<F>(
    reflect: &ReflectService,
    fiber: &PluginFiber,
    name: impl Into<String>,
    invoke: F,
    check: Option<AvailabilityCheck>,
) -> Result<ServiceRegistration<CallableService>, ReflectError>
where
    F: Fn(Vec<Value>) -> Value + Send + Sync + 'static,
{
    let name = name.into();
    let callable = create_callable(
        name.clone(),
        Tracker {
            associate: Some(name.clone()),
            property: Some("ctx".into()),
            no_shadow: false,
        },
        invoke,
    );
    register_service(reflect, fiber, name, callable, check)
}

/// Trait implemented by services that consume intercept metadata.
///
/// The default merge is JavaScript `Object.assign({}, ...values)` for object
/// values; services can override `merge_intercept` for custom semantics.
pub trait InterceptService: Send + Sync {
    fn service_name(&self) -> &str;

    /// Merge intercept metadata values, lowest precedence first.
    fn merge_intercept(&self, values: &[Value]) -> Value {
        merge_intercept_values(values)
    }
}

/// Resolve the intercept metadata visible to the caller at `fiber`.
///
/// Ordering follows upstream exactly at the logical model level: the injecting
/// fiber's value is lowest precedence, then root-to-leaf intercepts, with later
/// values overriding earlier object keys. `u097a::Context` stores flattened
/// intercept maps, so unchanged inherited values are deduplicated rather than
/// rediscovered through prototype identity.
pub fn resolve_intercept<S: InterceptService + ?Sized>(service: &S, fiber: &PluginFiber) -> Value {
    let mut chain = Vec::new();
    let mut current = Some(fiber.clone());
    while let Some(item) = current {
        chain.push(item.clone());
        current = item.parent();
    }
    chain.reverse();

    let mut values = Vec::<Value>::new();
    let mut inherited: Option<Value> = None;
    for item in chain {
        let map = item.ctx().intercept_map();
        if let Some(value) = map.get(service.service_name()) {
            if inherited.as_ref() != Some(value) {
                values.push(value.clone());
            }
            inherited = Some(value.clone());
        }
    }

    // The dependency declaration of the admitting fiber applies first (lowest
    // precedence), matching upstream `values.unshift(value)`.
    if let Some(located) = locate(fiber, service.service_name()) {
        if let Some(admitting) = located.fiber {
            if let Some(value) = admitting.inject().get(service.service_name()) {
                if !value.is_null() {
                    values.insert(0, value.clone());
                }
            }
        }
    }
    service.merge_intercept(&values)
}

/// Extended service facade. JavaScript uses `Object.create(this)` or a callable
/// wrapper and then assigns props; Rust callers provide a projection closure so
/// extension remains typed and explicit.
pub fn extend_service<T, U>(
    service: &Arc<T>,
    tracker: Tracker,
    use_site: Context,
    extend: impl FnOnce(Arc<T>) -> U,
) -> super::utils::Traceable<U> {
    super::utils::Traceable {
        value: extend(service.clone()),
        tracker,
        def_site: None,
        use_site,
    }
}

/// Dynamic instance check approximation. Rust type identity is compile-time;
/// this helper checks the stable service name metadata instead of walking
/// constructor/prototype objects.
pub fn service_instance_matches(metadata: &ServiceMetadata, expected_name: &str) -> bool {
    metadata.name == expected_name
}

/// Re-exported for discoverability: upstream `Service.tracker` metadata shape.
pub fn service_tracker(name: &str) -> Tracker {
    Tracker {
        associate: Some(name.to_owned()),
        property: Some("ctx".into()),
        no_shadow: false,
    }
}

/// Assert the exact symbol keys retained for protocol compatibility.
pub fn symbol_keys() -> [&'static str; 8] {
    [
        symbols::INIT,
        symbols::CHECK,
        symbols::INVOKE,
        symbols::METADATA,
        symbols::EXTEND,
        symbols::TRACKER,
        symbols::MERGE_INTERCEPT,
        symbols::RESOLVE_INTERCEPT,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u097a::Context;
    use crate::units::u097b::registry::{PluginFiber, RegistryService};
    use dsh_prelude::serde_json::json;

    struct TestService {
        name: String,
    }

    impl InterceptService for TestService {
        fn service_name(&self) -> &str {
            &self.name
        }
    }

    fn install() -> (ReflectService, PluginFiber) {
        let ctx = Context::new();
        let reflect = ReflectService::new(ctx.clone());
        let registry = RegistryService::new(ctx.clone(), reflect.clone());
        let root = PluginFiber::root(ctx, registry, reflect.clone());
        (reflect, root)
    }

    #[tokio::test]
    async fn service_registration_is_effect_owned() {
        let (reflect, root) = install();
        let registration = register_service(
            &reflect,
            &root,
            "test",
            Arc::new(TestService {
                name: "test".into(),
            }),
            None,
        )
        .unwrap();
        assert!(reflect.get_typed::<TestService>("test", true).is_some());
        (registration.dispose)().await;
        assert!(reflect.get_typed::<TestService>("test", false).is_none());
    }

    #[tokio::test]
    async fn callable_service_invokes_explicit_body() {
        let (reflect, root) = install();
        let registration =
            register_callable_service(&reflect, &root, "call", |args| json!(args.len()), None)
                .unwrap();
        assert_eq!(registration.value.invoke(vec![json!(1)]), json!(1));
    }

    #[test]
    fn intercept_merge_is_shallow_and_ordered() {
        struct Merge;
        impl InterceptService for Merge {
            fn service_name(&self) -> &str {
                "m"
            }
        }
        assert_eq!(
            Merge.merge_intercept(&[json!({"a": 1, "b": 1}), json!({"b": 2})]),
            json!({"a": 1, "b": 2})
        );
    }
}
