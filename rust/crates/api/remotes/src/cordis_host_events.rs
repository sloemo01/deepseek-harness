//! Integration adapter backing the narrow Host event facade with the native
//! Cordis event plane.
//!
//! This module owns only type adaptation: listener lifetime, removal, ordering,
//! waterfall composition, and short-circuit behavior live in `dsh-cordis`.

use crate::units::u010b::events::{
    EmitEventError, EmitListener, EventListenerDisposer, HostEventRegistry, HostWaterfallError,
    WaterfallCall,
};
use dsh_cordis::{
    Context, EventError, EventListener as CordisEmitListener, EventPlane, SharedNext,
    SharedWaterfallListener,
};
use serde_json::Value;
use std::sync::Arc;

type HostWaterfallOutput = Result<Option<Value>, HostWaterfallError>;
type HostSharedNext = SharedNext<WaterfallCall, HostWaterfallOutput>;
type FacadeWaterfallListener = dyn crate::units::u010b::events::WaterfallListener;

struct EmitAdapter {
    event: &'static str,
    listener: EmitListener,
}

impl CordisEmitListener<Vec<Value>> for EmitAdapter {
    fn call(&self, input: &Vec<Value>) -> Result<(), EventError> {
        (self.listener)(input.clone()).map_err(|error: EmitEventError| {
            EventError::new(self.event, format!("{}: {}", error.name, error.message))
        })
    }
}

struct WaterfallAdapter {
    listener: Arc<FacadeWaterfallListener>,
}

impl SharedWaterfallListener<WaterfallCall, HostWaterfallOutput> for WaterfallAdapter {
    fn call(
        &self,
        input: WaterfallCall,
        next: HostSharedNext,
    ) -> dsh_cordis::BoxFuture<'static, HostWaterfallOutput> {
        self.listener.call(input, Box::new(move || next.run()))
    }
}

/// Host event registry backed by one native Cordis [`EventPlane`].
///
/// Construct this within the activation that owns the remote contribution.
/// Registration failures are loud because Cordis only exposes `ctx.on()` while
/// that activation is live; silently accepting them would make the Gateway
/// believe a listener existed when it does not.
pub struct CordisHostEventRegistry {
    plane: Arc<EventPlane>,
    ctx: Context,
}

impl CordisHostEventRegistry {
    pub fn new(plane: Arc<EventPlane>, ctx: Context) -> Self {
        Self { plane, ctx }
    }

    pub fn plane(&self) -> Arc<EventPlane> {
        self.plane.clone()
    }
}

impl HostEventRegistry for CordisHostEventRegistry {
    fn on_emit(&self, event: &'static str, listener: EmitListener) -> EventListenerDisposer {
        let registration = self
            .plane
            .event::<Vec<Value>>(event)
            .on(&self.ctx, false, EmitAdapter { event, listener })
            .expect("Host event registration outside its owning Cordis activation");
        EventListenerDisposer::new(move || {
            registration.dispose();
        })
    }

    fn on_waterfall(
        &self,
        event: &'static str,
        listener: Arc<FacadeWaterfallListener>,
    ) -> EventListenerDisposer {
        let registration = self
            .plane
            .shared_waterfall::<WaterfallCall, HostWaterfallOutput>(event)
            .on(&self.ctx, false, WaterfallAdapter { listener })
            .expect("Host waterfall registration outside its owning Cordis activation");
        EventListenerDisposer::new(move || {
            registration.dispose();
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u010b::events::{ForwardedWaterfallRequest, WaterfallFuture, WaterfallNext};
    use async_trait::async_trait;
    use dsh_cordis::{Plugin, Runtime};
    use serde_json::Map;

    struct RegisteringPlugin {
        registry_out: Arc<std::sync::Mutex<Option<Arc<CordisHostEventRegistry>>>>,
    }

    #[async_trait]
    impl Plugin for RegisteringPlugin {
        fn name(&self) -> &'static str {
            "registering"
        }

        async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
            let registry = Arc::new(CordisHostEventRegistry::new(
                Arc::new(EventPlane::new()),
                ctx.clone(),
            ));
            *self.registry_out.lock().unwrap() = Some(registry);
            Ok(())
        }
    }

    struct Delegate;
    impl crate::units::u010b::events::WaterfallListener for Delegate {
        fn call(&self, _call: WaterfallCall, next: WaterfallNext) -> WaterfallFuture {
            next()
        }
    }

    #[tokio::test]
    async fn adapter_registers_scoped_emit_and_waterfall_listeners() {
        let out = Arc::new(std::sync::Mutex::new(None));
        let plugin = RegisteringPlugin {
            registry_out: out.clone(),
        };
        let mut runtime = Runtime::new();
        runtime.mount(&plugin).await.unwrap();
        let registry = out.lock().unwrap().clone().unwrap();

        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_listener = seen.clone();
        let emit = registry.on_emit(
            "fixture/emit",
            Arc::new(move |args| {
                *seen_listener.lock().unwrap() = args;
                Ok(())
            }),
        );
        registry
            .plane()
            .event::<Vec<Value>>("fixture/emit")
            .emit(&vec![Value::from(3)])
            .unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![Value::from(3)]);
        emit.dispose();
        registry
            .plane()
            .event::<Vec<Value>>("fixture/emit")
            .emit(&vec![Value::from(4)])
            .unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![Value::from(3)]);

        let waterfall_disposer = registry.on_waterfall("fixture/waterfall", Arc::new(Delegate));
        let result = registry
            .plane()
            .shared_waterfall::<WaterfallCall, HostWaterfallOutput>("fixture/waterfall")
            .dispatch(
                WaterfallCall {
                    carrier_agent: None,
                    request: ForwardedWaterfallRequest::new(Map::new()),
                },
                |_| Box::pin(async { Ok(Some(Value::from("fallback"))) }),
            )
            .await;
        assert_eq!(result.unwrap(), Some(Value::from("fallback")));
        waterfall_disposer.dispose();

        runtime.shutdown().await;
    }
}
