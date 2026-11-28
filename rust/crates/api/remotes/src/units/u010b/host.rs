//! Host-side forwarded-event adapter and plugin body.

use crate::cordis_host_events::CordisHostEventRegistry;
use crate::units::u010b::events::{
    EmitEventError, EventListenerDisposer, HostEventRegistry, HostWaterfallError, WaterfallCall,
    WaterfallFuture, WaterfallListener, WaterfallNext, is_lossless_json_value,
};
use crate::units::u010b::queue::{RemoteEventQueue, RemoteEventStream};
use crate::units::u010b::remote_events::{
    API_REMOTE_FORWARDED_EVENTS, ForwardedEventEntry, ForwardedEventMode, ForwardedEventResource,
};
use anyhow::anyhow;
use async_trait::async_trait;
use dsh_api_gateway::units::u001::access::{
    ResourceArgument, ResourceReader, ResourceReaders, ResourceValue,
};
use dsh_api_gateway::units::u001::error::RemoteFailure;
use dsh_api_gateway::units::u001::host_api::TypertGatewayRuntime;
use dsh_api_gateway::units::u001::host_events::{
    RemoteEventBroker, RemoteEventContinuation, RemoteEventSourceRegistration,
    TypertRemoteEventDispatch, TypertRemoteEventFrame, TypertRemoteEventInvocation,
    TypertRemoteEventOutcome, TypertRemoteEventSource,
};
use dsh_api_gateway::units::u001::protocol::RemoteEventHostInfo;
use dsh_api_gateway::units::u001::types::CancelToken;
use dsh_cordis::{Context, EVENT_PLANE_SERVICE_KEY, EventPlane, Plugin};
use futures::StreamExt;
use serde_json::Value;
use std::sync::Arc;

/// Required Host service named by the oracle's `inject = ['typertGateway']`.
/// Native composition currently expresses this as constructor injection of
/// [`ForwardedEventGateway`] because the shared Cordis service plane is owned
/// by another migration lane.
pub const HOST_INJECT: &[&str] = &["typertGateway"];

/// Gateway capability consumed by the Host plugin.
///
/// The TypeScript service is `ctx.typertGateway`. Rust's Gateway lane exposes
/// the broker/runtime split while HTTP admission is being migrated, so this
/// narrow facade names only the one operation this assembly uses.
pub trait ForwardedEventGateway: Send + Sync {
    /// Register the sole application event source.
    fn register_remote_events(
        &self,
        source: TypertRemoteEventSource,
        host: RemoteEventHostInfo,
    ) -> Result<RemoteEventSourceRegistration, RemoteFailure>;
}

impl ForwardedEventGateway for RemoteEventBroker {
    fn register_remote_events(
        &self,
        source: TypertRemoteEventSource,
        host: RemoteEventHostInfo,
    ) -> Result<RemoteEventSourceRegistration, RemoteFailure> {
        RemoteEventBroker::register_remote_events(self, source, host)
    }
}

impl ForwardedEventGateway for TypertGatewayRuntime {
    fn register_remote_events(
        &self,
        source: TypertRemoteEventSource,
        host: RemoteEventHostInfo,
    ) -> Result<RemoteEventSourceRegistration, RemoteFailure> {
        self.events.register_remote_events(source, host)
    }
}

fn direct_session_reader() -> ResourceReader {
    Arc::new(|args: &[ResourceArgument]| {
        Ok(match args.first() {
            Some(ResourceArgument::Value(value)) => ResourceValue::Value(value.clone()),
            Some(ResourceArgument::Absent) | None => ResourceValue::Absent,
            Some(ResourceArgument::Cancellation(_)) => ResourceValue::Absent,
        })
    })
}

fn summary_session_reader() -> ResourceReader {
    Arc::new(|args: &[ResourceArgument]| {
        let Some(argument) = args.first() else {
            // JavaScript `(undefined).sessionId` throws before a resource is produced.
            return Err("api-session summary argument is absent".to_owned());
        };
        let ResourceArgument::Value(value) = argument else {
            return Err("api-session summary argument is absent".to_owned());
        };
        if value.is_null() {
            // JavaScript `(null).sessionId` throws; malformed notifications are
            // invalidated by the Gateway rather than widened to global access.
            return Err("api-session summary argument is null".to_owned());
        }
        Ok(value
            .as_object()
            .and_then(|summary| summary.get("sessionId"))
            .cloned()
            .map_or(ResourceValue::Absent, ResourceValue::Value))
    })
}

/// Construct the resource reader declaration carried by one emitted frame.
pub fn resource_readers(entry: &ForwardedEventEntry) -> Option<ResourceReaders> {
    let reader = match entry.resource? {
        ForwardedEventResource::SessionIdentity => direct_session_reader(),
        ForwardedEventResource::SessionSummary => summary_session_reader(),
    };
    Some(vec![("session".to_owned(), reader)])
}

/// Reject an allowlisted ordinary event whose runtime arguments are not
/// lossless JSON data, using the oracle's exact diagnostic shape.
fn assert_json_args(event: &str, args: &[Value]) -> Result<(), EmitEventError> {
    for (index, argument) in args.iter().enumerate() {
        if !is_lossless_json_value(argument) {
            return Err(EmitEventError::error(format!(
                "forwarded host event {event:?} argument {index} is not lossless JSON data"
            )));
        }
    }
    Ok(())
}

async fn delegate_next(next: WaterfallNext) -> Result<Option<Value>, HostWaterfallError> {
    // The oracle invokes `next` from a microtask even when the queue is closed
    // or every Client delegated. Yielding preserves that non-synchronous ordering.
    tokio::task::yield_now().await;
    next().await
}

/// Bridge one scoped Cordis waterfall through the Gateway-owned pending event.
pub async fn forward_waterfall(
    queue: Arc<RemoteEventQueue>,
    event: &'static str,
    call: WaterfallCall,
    next: WaterfallNext,
) -> Result<Option<Value>, HostWaterfallError> {
    let Some(carrier_agent) = call.carrier_agent else {
        return delegate_next(next).await;
    };
    let Some(agent) = call.request.agent.clone() else {
        return Err(HostWaterfallError::type_error(format!(
            "forwarded scoped event {event:?} must carry its Agent directly"
        )));
    };
    if !agent.same_agent(&carrier_agent) {
        return Err(HostWaterfallError::type_error(format!(
            "forwarded scoped event {event:?} must carry its Agent directly"
        )));
    }
    if !call.request.fields.values().all(is_lossless_json_value) {
        return Err(HostWaterfallError::type_error(
            "api gateway: Remote event request is not lossless JSON data",
        ));
    }

    let (continuation, receiver) = RemoteEventContinuation::channel();
    let invocation = TypertRemoteEventInvocation {
        event: event.to_owned(),
        request: call.request.fields,
        agent_id: agent.id().to_owned(),
        signal: call.request.signal,
        context_released: agent.context_released(),
        continuation,
    };
    if !queue.push(TypertRemoteEventDispatch::Invocation(invocation)) {
        return delegate_next(next).await;
    }

    match receiver.await {
        Ok(Ok(TypertRemoteEventOutcome::Result { value })) => Ok(value),
        Ok(Ok(TypertRemoteEventOutcome::Next)) => delegate_next(next).await,
        Ok(Err(rejection)) => Err(HostWaterfallError::from_rejection(rejection)),
        Err(_) => Err(HostWaterfallError::error(
            "api-remotes: forwarded Remote event continuation dropped",
        )),
    }
}

struct ForwardingWaterfallListener {
    queue: Arc<RemoteEventQueue>,
    event: &'static str,
}

impl WaterfallListener for ForwardingWaterfallListener {
    fn call(&self, call: WaterfallCall, next: WaterfallNext) -> WaterfallFuture {
        let queue = self.queue.clone();
        let event = self.event;
        Box::pin(async move { forward_waterfall(queue, event, call, next).await })
    }
}

/// Create the sole queue and listener set consumed by the registered Gateway.
///
/// All listeners are attached synchronously before the factory returns, matching
/// the TypeScript source contract. Their disposal order is intentionally the
/// registration order (not reverse order), mirroring the oracle cleanup loop.
pub fn remote_event_source(registry: Arc<dyn HostEventRegistry>) -> TypertRemoteEventSource {
    Arc::new(move |signal: CancelToken| {
        let queue = Arc::new(RemoteEventQueue::new());
        let mut disposers: Vec<EventListenerDisposer> = Vec::new();
        for entry in API_REMOTE_FORWARDED_EVENTS {
            match entry.mode {
                ForwardedEventMode::Emit => {
                    let event = entry.event;
                    let frame_queue = queue.clone();
                    let readers = resource_readers(entry);
                    disposers.push(registry.on_emit(
                        event,
                        Arc::new(move |args: Vec<Value>| {
                            assert_json_args(event, &args)?;
                            let _ = frame_queue.push_frame(TypertRemoteEventFrame {
                                event: event.to_owned(),
                                args,
                                resources: readers.clone(),
                            });
                            Ok(())
                        }),
                    ));
                }
                ForwardedEventMode::Waterfall => {
                    disposers.push(registry.on_waterfall(
                        entry.event,
                        Arc::new(ForwardingWaterfallListener {
                            queue: queue.clone(),
                            event: entry.event,
                        }),
                    ));
                }
            }
        }
        RemoteEventStream::new(queue, signal, move || {
            for disposer in disposers {
                disposer.dispose();
            }
        })
        .boxed()
    })
}

/// Register this application's selected Cordis event source with the Gateway.
pub fn register_forwarded_events(
    gateway: &dyn ForwardedEventGateway,
    registry: Arc<dyn HostEventRegistry>,
    home: impl Into<String>,
) -> Result<RemoteEventSourceRegistration, RemoteFailure> {
    gateway.register_remote_events(
        remote_event_source(registry),
        RemoteEventHostInfo { home: home.into() },
    )
}

/// Host account home in the same role as Node `os.homedir()`.
pub fn host_home() -> String {
    std::env::home_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Native Host plugin body for `packages/api/remotes/src/index.ts`.
///
/// The event registry is constructed inside this activation because Cordis
/// listener registration is an activation effect. Only the Gateway remains
/// constructor-injected until its owning lane publishes the `typertGateway`
/// service at the composition root.
pub struct ApiRemotesPlugin {
    gateway: Arc<dyn ForwardedEventGateway>,
    home: String,
}

impl ApiRemotesPlugin {
    /// Construct the plugin using the platform home directory.
    pub fn new(gateway: Arc<dyn ForwardedEventGateway>) -> Self {
        Self::with_home(gateway, host_home())
    }

    /// Construct the plugin with an explicit home, useful for controlled tests.
    pub fn with_home(gateway: Arc<dyn ForwardedEventGateway>, home: impl Into<String>) -> Self {
        Self {
            gateway,
            home: home.into(),
        }
    }
}

#[async_trait]
impl Plugin for ApiRemotesPlugin {
    fn name(&self) -> &'static str {
        "api-remotes"
    }

    async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
        let plane = ctx
            .get::<EventPlane>(EVENT_PLANE_SERVICE_KEY)
            .ok_or_else(|| anyhow!("api-remotes: cordis event plane service is unavailable"))?;
        let registry: Arc<dyn HostEventRegistry> =
            Arc::new(CordisHostEventRegistry::new(plane, ctx.clone()));
        let registration =
            register_forwarded_events(self.gateway.as_ref(), registry, self.home.clone())
                .map_err(|failure| anyhow!("{}: {}", failure.code, failure.message))?;
        ctx.effect(move || async move {
            registration.dispose().await;
        })
        .map_err(|error| anyhow!("api-remotes: failed to register Gateway disposal: {error}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u010b::events::{AgentHandle, ForwardedWaterfallRequest};
    use dsh_cordis::{EventPlaneProvider, Runtime};
    use serde_json::{Map, json};
    use std::sync::Mutex;

    #[tokio::test]
    async fn plugin_registers_the_allowlist_on_the_activation_event_plane() {
        let plane = Arc::new(EventPlane::new());
        let provider = EventPlaneProvider::new(plane.clone());
        let gateway: Arc<dyn ForwardedEventGateway> = Arc::new(RemoteEventBroker::default());
        let plugin = ApiRemotesPlugin::with_home(gateway, "/tmp/dsh-test");
        let mut runtime = Runtime::new();
        runtime.mount(&provider).await.unwrap();
        runtime.mount(&plugin).await.unwrap();

        let event = plane.event::<Vec<Value>>("commands/change");
        assert_eq!(event.listener_count(), 1);
        runtime.shutdown().await;
        assert_eq!(event.listener_count(), 0);
    }

    #[tokio::test]
    async fn plugin_fails_loudly_without_the_activation_event_plane() {
        let gateway: Arc<dyn ForwardedEventGateway> = Arc::new(RemoteEventBroker::default());
        let plugin = ApiRemotesPlugin::with_home(gateway, "/tmp/dsh-test");
        let mut runtime = Runtime::new();
        let error = runtime.mount(&plugin).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cordis event plane service is unavailable")
        );
    }

    #[derive(Default)]
    struct BusState {
        next_id: u64,
        emit: Vec<(u64, &'static str, crate::units::u010b::events::EmitListener)>,
        waterfall: Vec<(u64, &'static str, Arc<dyn WaterfallListener>)>,
        disposals: Vec<u64>,
    }

    #[derive(Clone, Default)]
    struct TestBus {
        state: Arc<Mutex<BusState>>,
    }

    impl TestBus {
        fn counts(&self) -> (usize, usize, usize) {
            let state = self.state.lock().unwrap();
            (
                state.emit.len(),
                state.waterfall.len(),
                state.disposals.len(),
            )
        }

        fn emit(
            &self,
            event: &'static str,
            args: Vec<Value>,
        ) -> Result<(), crate::units::u010b::events::EmitEventError> {
            let listeners = self
                .state
                .lock()
                .unwrap()
                .emit
                .iter()
                .filter(|(_, candidate, _)| *candidate == event)
                .map(|(_, _, listener)| listener.clone())
                .collect::<Vec<_>>();
            for listener in listeners {
                listener(args.clone())?;
            }
            Ok(())
        }

        fn waterfall_listener(&self, event: &'static str) -> Arc<dyn WaterfallListener> {
            self.state
                .lock()
                .unwrap()
                .waterfall
                .iter()
                .find(|(_, candidate, _)| *candidate == event)
                .map(|(_, _, listener)| listener.clone())
                .expect("listener registered")
        }
    }

    impl HostEventRegistry for TestBus {
        fn on_emit(
            &self,
            event: &'static str,
            listener: crate::units::u010b::events::EmitListener,
        ) -> EventListenerDisposer {
            let mut state = self.state.lock().unwrap();
            state.next_id += 1;
            let id = state.next_id;
            state.emit.push((id, event, listener));
            let bus_state = self.state.clone();
            EventListenerDisposer::new(move || {
                let mut state = bus_state.lock().unwrap();
                state.emit.retain(|(candidate, _, _)| *candidate != id);
                state.disposals.push(id);
            })
        }

        fn on_waterfall(
            &self,
            event: &'static str,
            listener: Arc<dyn WaterfallListener>,
        ) -> EventListenerDisposer {
            let mut state = self.state.lock().unwrap();
            state.next_id += 1;
            let id = state.next_id;
            state.waterfall.push((id, event, listener));
            let bus_state = self.state.clone();
            EventListenerDisposer::new(move || {
                let mut state = bus_state.lock().unwrap();
                state.waterfall.retain(|(candidate, _, _)| *candidate != id);
                state.disposals.push(id);
            })
        }
    }

    #[test]
    fn session_resource_readers_match_the_declared_shapes() {
        let direct = API_REMOTE_FORWARDED_EVENTS
            .iter()
            .find(|entry| entry.event == "api-session/status")
            .unwrap();
        let readers = resource_readers(direct).unwrap();
        let value = readers[0].1(&[ResourceArgument::Value(json!("session-1"))]).unwrap();
        assert_eq!(value, ResourceValue::Value(json!("session-1")));
        assert_eq!(readers[0].1(&[]).unwrap(), ResourceValue::Absent);

        let summary = API_REMOTE_FORWARDED_EVENTS
            .iter()
            .find(|entry| entry.event == "api-session/added")
            .unwrap();
        let readers = resource_readers(summary).unwrap();
        let value =
            readers[0].1(&[ResourceArgument::Value(json!({"sessionId": "session-2"}))]).unwrap();
        assert_eq!(value, ResourceValue::Value(json!("session-2")));
        assert!(readers[0].1(&[]).is_err());
        assert!(readers[0].1(&[ResourceArgument::Value(Value::Null)]).is_err());
    }

    #[tokio::test]
    async fn source_attaches_the_allowlist_before_returning_and_cleans_it_on_drop() {
        let bus = TestBus::default();
        let source = remote_event_source(Arc::new(bus.clone()));
        let token = CancelToken::new();
        let mut stream = source(token);
        assert_eq!(bus.counts(), (29, 2, 0));

        bus.emit("commands/change", vec![json!({"revision": 1})])
            .unwrap();
        let item = stream.next().await.expect("frame").expect("frame ok");
        let TypertRemoteEventDispatch::Frame(frame) = item else {
            panic!("expected notification")
        };
        assert_eq!(frame.event, "commands/change");
        assert_eq!(frame.args, vec![json!({"revision": 1})]);
        assert!(frame.resources.is_none());

        drop(stream);
        assert_eq!(bus.counts(), (0, 0, 31));
        assert_eq!(
            bus.state.lock().unwrap().disposals,
            (1..=31).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn emit_rejects_non_lossless_json_without_poisoning_the_stream() {
        let bus = TestBus::default();
        let source = remote_event_source(Arc::new(bus.clone()));
        let mut stream = source(CancelToken::new());
        let error = bus
            .emit(
                "settings/document-updated",
                vec![json!("ui-theme"), json!(-0.0)],
            )
            .unwrap_err();
        assert_eq!(error.name, "Error");
        assert_eq!(
            error.message,
            "forwarded host event \"settings/document-updated\" argument 1 is not lossless JSON data"
        );

        bus.emit(
            "settings/document-updated",
            vec![json!("ui-theme"), json!(2)],
        )
        .unwrap();
        let item = stream.next().await.expect("frame").expect("frame ok");
        let TypertRemoteEventDispatch::Frame(frame) = item else {
            panic!("expected notification")
        };
        assert_eq!(frame.args, vec![json!("ui-theme"), json!(2)]);
    }

    #[tokio::test]
    async fn waterfall_result_resumes_the_host_listener() {
        let bus = TestBus::default();
        let source = remote_event_source(Arc::new(bus.clone()));
        let mut stream = source(CancelToken::new());
        let listener = bus.waterfall_listener("approval/request");
        let agent = AgentHandle::new("agent-1", CancelToken::new());
        let mut fields = Map::new();
        fields.insert("prompt".to_owned(), json!("allow?"));
        let call = WaterfallCall {
            carrier_agent: Some(agent.clone()),
            request: ForwardedWaterfallRequest {
                fields,
                agent: Some(agent),
                signal: None,
            },
        };
        let next: WaterfallNext = Box::new(|| Box::pin(async { Ok(Some(json!("fallback"))) }));
        let task = tokio::spawn(listener.call(call, next));
        tokio::task::yield_now().await;

        let item = stream
            .next()
            .await
            .expect("invocation")
            .expect("invocation ok");
        let TypertRemoteEventDispatch::Invocation(mut invocation) = item else {
            panic!("expected invocation")
        };
        assert_eq!(invocation.event, "approval/request");
        assert_eq!(invocation.agent_id, "agent-1");
        assert_eq!(invocation.request.get("prompt"), Some(&json!("allow?")));
        invocation
            .continuation
            .resolve(TypertRemoteEventOutcome::Result {
                value: Some(json!("client")),
            });
        assert_eq!(task.await.unwrap().unwrap(), Some(json!("client")));

        let agent = AgentHandle::new("agent-1", CancelToken::new());
        let call = WaterfallCall {
            carrier_agent: Some(agent.clone()),
            request: ForwardedWaterfallRequest {
                fields: Map::new(),
                agent: Some(agent),
                signal: None,
            },
        };
        let next: WaterfallNext = Box::new(|| Box::pin(async { Ok(Some(json!("fallback"))) }));
        let task = tokio::spawn(listener.call(call, next));
        tokio::task::yield_now().await;
        let item = stream
            .next()
            .await
            .expect("invocation")
            .expect("invocation ok");
        let TypertRemoteEventDispatch::Invocation(mut invocation) = item else {
            panic!("expected invocation")
        };
        invocation
            .continuation
            .resolve(TypertRemoteEventOutcome::Next);
        assert_eq!(task.await.unwrap().unwrap(), Some(json!("fallback")));
    }

    #[tokio::test]
    async fn waterfall_delegates_for_an_uncarried_scope_and_rejects_agent_mismatch() {
        let queue = Arc::new(RemoteEventQueue::new());
        let agent = AgentHandle::new("agent-1", CancelToken::new());
        let call = WaterfallCall {
            carrier_agent: None,
            request: ForwardedWaterfallRequest::new(Map::new()),
        };
        let next: WaterfallNext = Box::new(|| Box::pin(async { Ok(Some(json!("fallback"))) }));
        assert_eq!(
            forward_waterfall(queue.clone(), "approval/request", call, next)
                .await
                .unwrap(),
            Some(json!("fallback"))
        );

        let other = AgentHandle::new("agent-1", CancelToken::new());
        let call = WaterfallCall {
            carrier_agent: Some(agent),
            request: ForwardedWaterfallRequest {
                fields: Map::new(),
                agent: Some(other),
                signal: None,
            },
        };
        let next: WaterfallNext = Box::new(|| Box::pin(async { Ok(None) }));
        let error = forward_waterfall(queue.clone(), "approval/request", call, next)
            .await
            .unwrap_err();
        assert_eq!(error.name, "TypeError");
        assert_eq!(
            error.message,
            "forwarded scoped event \"approval/request\" must carry its Agent directly"
        );

        let agent = AgentHandle::new("agent-1", CancelToken::new());
        let mut fields = Map::new();
        fields.insert("questions".to_owned(), json!([{"score": -0.0}]));
        let call = WaterfallCall {
            carrier_agent: Some(agent.clone()),
            request: ForwardedWaterfallRequest {
                fields,
                agent: Some(agent),
                signal: None,
            },
        };
        let next: WaterfallNext = Box::new(|| Box::pin(async { Ok(None) }));
        let error = forward_waterfall(queue, "approval/request", call, next)
            .await
            .unwrap_err();
        assert_eq!(error.name, "TypeError");
        assert_eq!(
            error.message,
            "api gateway: Remote event request is not lossless JSON data"
        );
    }
}
