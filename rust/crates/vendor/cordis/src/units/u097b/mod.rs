//! Rust port of the `vendor/cordis` reflection, registry, service and utility
//! half owned by migration unit `u097b`.
//!
//! The JavaScript implementation uses proxies, symbols, constructor detection
//! and prototype mutation. Native Rust makes those operations explicit:
//! services are type-erased `Arc` values at the composition boundary, plugin
//! shapes are declared by `PluginSpec`, and object/proxy helpers operate on
//! explicit descriptors or wrapper values. The lifecycle-facing semantics —
//! isolation keys, dependency epochs, active-state visibility, effect disposal
//! ordering, provision dependent retention, exact user-facing error strings and
//! intercept merge precedence — are implemented behaviorally in these modules.
//!
//! Cross-lane integration note: `u097a`'s public `Fiber` does not expose uid
//! assignment, dependency storage, parent links, provisions, committed views or
//! epoch state (all private in the TypeScript source). This unit therefore
//! implements `PluginFiber` as the narrow logical-fiber facade while using the
//! `u097a` context/event/effect primitives underneath. Integrators should use
//! `install_cordis` below rather than constructing the pieces inconsistently.

pub mod reflect;
pub mod registry;
pub mod service;
pub mod utils;

pub use reflect::{
    AccessorGet, AccessorProperty, AccessorSet, Impl, ImplRef, Located, MixinKeys, MixinService,
    MixinTarget, Property, ReflectError, ReflectService, ServiceValue, availability_check,
    install_reflection, is_special_reflection_property, locate,
};
pub use registry::{
    ConfigValidator, FnValidator, Inject, PluginCallback, PluginContext, PluginFiber, PluginKind,
    PluginRuntime, PluginSpec, RegistryService, is_applicable, resolve_config, resolve_inject,
    transform_validator, validation_error,
};
pub use service::{
    InterceptService, ServiceMetadata, ServiceRegistration, register_callable_service,
    register_service, resolve_intercept, service_tracker,
};
pub use utils::{
    CallableService, ComposedError, DisposableList, PropertyDescriptor, PropertyKey, PrototypeNode,
    SharedAny, StackInfo, Traceable, Tracker, build_outer_stack, compose_error,
    compose_error_async, compose_long_stack, create_callable, downcast_shared, enhance_error_stack,
    get_property_descriptor, handle_error, is_object, is_special_property, join_prototype,
    merge_intercept_values, service_json_presence, symbols, with_props,
};

use crate::units::u097a::Context;

/// Installed reflection/registry pair plus the logical root fiber.
#[derive(Clone)]
pub struct CordisComposition {
    pub ctx: Context,
    pub reflect: ReflectService,
    pub registry: RegistryService,
    pub root: PluginFiber,
}

/// Install the complete u097b composition seam on a `u097a` root context.
pub fn install_cordis(ctx: Context) -> CordisComposition {
    let reflect = ReflectService::new(ctx.clone());
    let registry = RegistryService::new(ctx.clone(), reflect.clone());
    let root = PluginFiber::root(ctx.clone(), registry.clone(), reflect.clone());
    CordisComposition {
        ctx,
        reflect,
        registry,
        root,
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::units::u097a::EffectOutput;
    use dsh_prelude::serde_json::{Value, json};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[tokio::test]
    async fn parent_unload_disposes_child_plugin() {
        let composition = install_cordis(Context::new());
        let child_slot = Arc::new(std::sync::Mutex::new(None::<PluginFiber>));
        let child_slot2 = child_slot.clone();
        let child = PluginSpec::function(Some("child".to_owned()), |_ctx, _config| async {
            Ok(EffectOutput::None)
        });
        let parent = PluginSpec::function(Some("parent".to_owned()), move |ctx, _config| {
            let child = child.clone();
            let child_slot = child_slot2.clone();
            async move {
                let fiber = ctx.plugin(child, Value::Null)?;
                *child_slot.lock().unwrap() = Some(fiber);
                Ok(EffectOutput::None)
            }
        });
        let parent = composition
            .registry
            .plugin(&composition.root, parent, Value::Null)
            .unwrap();
        parent.wait().await.unwrap();
        let child = child_slot.lock().unwrap().clone().unwrap();
        child.wait().await.unwrap();
        assert_eq!(child.state(), crate::units::u097a::FiberState::Active);
        parent.dispose().await;
        assert_eq!(child.state(), crate::units::u097a::FiberState::Disposed);
    }

    #[tokio::test]
    async fn dependent_plugin_waits_for_service_and_unloads_when_it_leaves() {
        let composition = install_cordis(Context::new());
        let started = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicUsize::new(0));

        let consumer_started = started.clone();
        let consumer_stopped = stopped.clone();
        let spec = PluginSpec::function(Some("consumer".to_owned()), move |_ctx, _config| {
            let consumer_started = consumer_started.clone();
            let consumer_stopped = consumer_stopped.clone();
            async move {
                consumer_started.fetch_add(1, Ordering::SeqCst);
                Ok(EffectOutput::One(crate::units::u097a::disposable(
                    move || {
                        let consumer_stopped = consumer_stopped.clone();
                        async move {
                            consumer_stopped.fetch_add(1, Ordering::SeqCst);
                        }
                    },
                )))
            }
        })
        .inject(Inject::array(["svc"]));
        let consumer = composition
            .registry
            .plugin(&composition.root, spec, Value::Null)
            .unwrap();
        consumer.wait().await.unwrap();
        assert_eq!(consumer.state(), crate::units::u097a::FiberState::Pending);
        assert_eq!(started.load(Ordering::SeqCst), 0);

        let provider = PluginFiber::root(
            composition.ctx.clone(),
            composition.registry.clone(),
            composition.reflect.clone(),
        );
        let provision = composition
            .reflect
            .provide(&provider, "svc", Some(Arc::new(json!("ready"))), None)
            .unwrap();
        consumer.wait().await.unwrap();
        assert_eq!(consumer.state(), crate::units::u097a::FiberState::Active);
        assert_eq!(started.load(Ordering::SeqCst), 1);

        provision().await;
        consumer.wait().await.unwrap();
        assert_eq!(stopped.load(Ordering::SeqCst), 1);
    }
}
