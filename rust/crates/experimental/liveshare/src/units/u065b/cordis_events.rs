//! Adapter backing LiveShare enforcement's event facade with the native Cordis
//! event plane.
//!
//! The adapter owns only representation and registration glue. Ordering,
//! activation-scoped disposal, listener snapshots, and waterfall
//! short-circuit/delegation semantics remain in `dsh-cordis`.

use super::fork_enforcement::{
    EnforcementContext, ForkGuardOwner, FsTarget, FsVersion, FsWriteIntent, RegistrationDisposer,
    ToolExecution, ToolExecutionListener, ToolRegistry, ToolResultListener,
};
use async_trait::async_trait;
use dsh_cordis::{
    BoxFuture, Context, EventError, EventListener, EventPlane, SharedNext, SharedWaterfallListener,
};
use dsh_core_tools::units::u022a::PreToolDecision;
use std::sync::Arc;

/// Input of the `fs/write-intent` and `fs/edit-intent` waterfalls as the
/// enforcement layer consumes them.
#[derive(Clone, Debug)]
pub struct FsWriteIntentCall {
    pub target: FsTarget,
    pub execution: ToolExecution,
}

/// Notification emitted after the filesystem observes one target version.
#[derive(Clone, Debug)]
pub struct FsObservation {
    pub target: FsTarget,
    pub version: FsVersion,
    pub execution: ToolExecution,
}

/// Cordis output of `tools/pre-execute`. `None` is the oracle's `undefined`
/// fallback and means the listener chain made no decision.
pub type PreExecuteWaterfallOutput = Option<PreToolDecision>;

struct PreExecuteObserver {
    listener: ToolExecutionListener,
}

impl SharedWaterfallListener<ToolExecution, PreExecuteWaterfallOutput> for PreExecuteObserver {
    fn call(
        &self,
        input: ToolExecution,
        next: SharedNext<ToolExecution, PreExecuteWaterfallOutput>,
    ) -> BoxFuture<'static, PreExecuteWaterfallOutput> {
        let listener = self.listener.clone();
        Box::pin(async move {
            listener(input).await;
            // Observation never replaces the policy chain. Delegating after the
            // listener settles preserves the oracle's pipeline ordering.
            next.run().await
        })
    }
}

struct ToolResultObserver {
    listener: ToolResultListener,
}

impl EventListener<ToolExecution> for ToolResultObserver {
    fn call(&self, input: &ToolExecution) -> Result<(), EventError> {
        (self.listener)(input.clone());
        Ok(())
    }
}

/// LiveShare enforcement context whose event operations use one activation's
/// Cordis [`EventPlane`]. Tool registration itself remains behind the
/// enforcement crate's scoped-registry facade because that product service is
/// owned by the tools migration lane.
pub struct CordisEnforcementContext {
    plane: Arc<EventPlane>,
    ctx: Context,
    tools: Arc<dyn ToolRegistry>,
    scope_key: Option<String>,
    fork_guard_owner: Option<Arc<ForkGuardOwner>>,
}

impl CordisEnforcementContext {
    /// Construct the adapter inside the activation that owns its listener
    /// registrations. `ctx` must remain the same activation for the lifetime of
    /// every registration made through this value.
    pub fn new(
        plane: Arc<EventPlane>,
        ctx: Context,
        tools: Arc<dyn ToolRegistry>,
        scope_key: Option<String>,
        fork_guard_owner: Option<Arc<ForkGuardOwner>>,
    ) -> Self {
        Self {
            plane,
            ctx,
            tools,
            scope_key,
            fork_guard_owner,
        }
    }

    pub fn plane(&self) -> Arc<EventPlane> {
        self.plane.clone()
    }
}

#[async_trait]
impl EnforcementContext for CordisEnforcementContext {
    fn tools(&self) -> Arc<dyn ToolRegistry> {
        self.tools.clone()
    }

    fn scope_key(&self) -> Option<String> {
        self.scope_key.clone()
    }

    async fn waterfall(
        &self,
        event: &str,
        target: &FsTarget,
        execution: &ToolExecution,
    ) -> Option<FsWriteIntent> {
        let call = FsWriteIntentCall {
            target: target.clone(),
            execution: execution.clone(),
        };
        let event = match event {
            "fs/write-intent" => "fs/write-intent",
            "fs/edit-intent" => "fs/edit-intent",
            _ => return None,
        };
        // The event names are fixed waterfall channels in the oracle. They
        // intentionally share this input/output representation while remaining
        // separately keyed registrations.
        let waterfall = self
            .plane
            .shared_waterfall::<FsWriteIntentCall, Option<FsWriteIntent>>(event);
        waterfall.dispatch(call, |_| Box::pin(async { None })).await
    }

    fn emit_fs_observed(&self, target: &FsTarget, version: FsVersion, execution: &ToolExecution) {
        let observation = FsObservation {
            target: target.clone(),
            version,
            execution: execution.clone(),
        };
        if let Err(error) = self
            .plane
            .event::<FsObservation>("fs/observed")
            .emit(&observation)
        {
            tracing::warn!(%error, "liveshare fs/observed listener failed");
        }
    }

    fn on_tools_pre_execute(
        &self,
        listener: ToolExecutionListener,
    ) -> Option<RegistrationDisposer> {
        let registration = self
            .plane
            .shared_waterfall::<ToolExecution, PreExecuteWaterfallOutput>("tools/pre-execute")
            .on(&self.ctx, false, PreExecuteObserver { listener })
            .ok()?;
        Some(RegistrationDisposer::new(move || {
            registration.dispose();
        }))
    }

    fn on_tools_result(&self, listener: ToolResultListener) -> Option<RegistrationDisposer> {
        let registration = self
            .plane
            .event::<ToolExecution>("tools/result")
            .on(&self.ctx, false, ToolResultObserver { listener })
            .ok()?;
        Some(RegistrationDisposer::new(move || {
            registration.dispose();
        }))
    }

    fn fork_guard_owner(&self) -> Option<Arc<ForkGuardOwner>> {
        self.fork_guard_owner.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u065b::fork_enforcement::{ToolDefinition, ToolGuard};
    use dsh_cordis::{EventPlaneProvider, Plugin, Runtime};
    use serde_json::Value;
    use std::sync::Mutex;

    struct EmptyTools;
    impl ToolRegistry for EmptyTools {
        fn get(&self, _: &str, _: Option<&str>) -> Option<Arc<dyn ToolDefinition>> {
            None
        }
        fn register(
            &self,
            _: Arc<dyn ToolDefinition>,
        ) -> Result<RegistrationDisposer, super::super::fork_enforcement::HarnessError> {
            Err(super::super::fork_enforcement::HarnessError::new(
                "TestError",
                "TEST",
                "no tools",
            ))
        }
        fn register_guard(&self, _: ToolGuard) -> Option<RegistrationDisposer> {
            None
        }
    }

    struct MountAdapter {
        plane: Arc<EventPlane>,
        out: Arc<Mutex<Option<CordisEnforcementContext>>>,
    }

    #[async_trait]
    impl Plugin for MountAdapter {
        fn name(&self) -> &'static str {
            "liveshare-enforcement-events-test"
        }

        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            *self.out.lock().unwrap() = Some(CordisEnforcementContext::new(
                self.plane.clone(),
                ctx.clone(),
                Arc::new(EmptyTools),
                Some("scope".to_owned()),
                None,
            ));
            Ok(())
        }
    }

    #[tokio::test]
    async fn pre_execute_registration_delegates_and_is_activation_scoped() {
        let plane = Arc::new(EventPlane::new());
        let provider = EventPlaneProvider::new(plane.clone());
        let out = Arc::new(Mutex::new(None));
        let mount = MountAdapter {
            plane: plane.clone(),
            out: out.clone(),
        };
        let mut runtime = Runtime::new();
        runtime.mount(&provider).await.unwrap();
        runtime.mount(&mount).await.unwrap();
        let adapter = out.lock().unwrap().take().expect("adapter mounted");

        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_listener = seen.clone();
        let registration = adapter
            .on_tools_pre_execute(Arc::new(move |execution| {
                let seen = seen_listener.clone();
                Box::pin(async move {
                    seen.lock().unwrap().push(execution.name);
                })
            }))
            .expect("registration");
        let waterfall =
            plane.shared_waterfall::<ToolExecution, PreExecuteWaterfallOutput>("tools/pre-execute");
        let output = waterfall
            .dispatch(ToolExecution::named("read", Value::Null), |_| {
                Box::pin(async { None })
            })
            .await;
        assert_eq!(output, None);
        assert_eq!(seen.lock().unwrap().as_slice(), ["read"]);

        registration.dispose();
        waterfall
            .dispatch(ToolExecution::named("write", Value::Null), |_| {
                Box::pin(async { None })
            })
            .await;
        assert_eq!(seen.lock().unwrap().as_slice(), ["read"]);

        let activation_seen = seen.clone();
        let _activation_registration = adapter
            .on_tools_pre_execute(Arc::new(move |execution| {
                let seen = activation_seen.clone();
                Box::pin(async move {
                    seen.lock().unwrap().push(execution.name);
                })
            }))
            .expect("registration");
        waterfall
            .dispatch(ToolExecution::named("edit", Value::Null), |_| {
                Box::pin(async { None })
            })
            .await;
        assert_eq!(seen.lock().unwrap().as_slice(), ["read", "edit"]);
        runtime.shutdown().await;
        waterfall
            .dispatch(ToolExecution::named("edit", Value::Null), |_| {
                Box::pin(async { None })
            })
            .await;
        assert_eq!(seen.lock().unwrap().as_slice(), ["read", "edit"]);
    }

    #[tokio::test]
    async fn write_intent_waterfall_uses_the_real_plane() {
        struct Rewrite;
        impl SharedWaterfallListener<FsWriteIntentCall, Option<FsWriteIntent>> for Rewrite {
            fn call(
                &self,
                input: FsWriteIntentCall,
                next: SharedNext<FsWriteIntentCall, Option<FsWriteIntent>>,
            ) -> BoxFuture<'static, Option<FsWriteIntent>> {
                Box::pin(async move {
                    assert_eq!(input.target.canonical_path, "/workspace/a");
                    next.run().await.or(Some(Value::from("intent")))
                })
            }
        }

        let plane = Arc::new(EventPlane::new());
        let provider = EventPlaneProvider::new(plane.clone());
        struct RegisterRewrite(Arc<EventPlane>);
        #[async_trait]
        impl Plugin for RegisterRewrite {
            fn name(&self) -> &'static str {
                "rewrite-test"
            }
            async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
                self.0
                    .shared_waterfall::<FsWriteIntentCall, Option<FsWriteIntent>>("fs/write-intent")
                    .on(ctx, false, Rewrite)?;
                Ok(())
            }
        }

        let out = Arc::new(Mutex::new(None));
        let mount = MountAdapter {
            plane: plane.clone(),
            out: out.clone(),
        };
        let rewrite = RegisterRewrite(plane.clone());
        let mut runtime = Runtime::new();
        runtime.mount(&provider).await.unwrap();
        runtime.mount(&rewrite).await.unwrap();
        runtime.mount(&mount).await.unwrap();
        let adapter = out.lock().unwrap().take().expect("adapter mounted");
        let result = adapter
            .waterfall(
                "fs/write-intent",
                &FsTarget::new("/workspace/a"),
                &ToolExecution::named("write", Value::Null),
            )
            .await;
        assert_eq!(result, Some(Value::from("intent")));
        runtime.shutdown().await;
    }
}
