//! Migration unit `u010b` for `packages/api/remotes`.
//!
//! Implements the application forwarded-event allowlist, the Host event-source
//! queue/waterfall adapter and plugin body, and the Client Remote assembly's
//! exact selection, mount, rollback, and disposal ordering. The TypeScript
//! package's cross-package type re-exports do not create runtime behavior in
//! Rust; owner crates export their own typed contracts. The narrow event-plane
//! facade is in `events.rs` and backed by `cordis_host_events`; generated
//! contribution objects remain narrow facades in `client.rs`.

pub mod client;
pub mod events;
pub mod host;
pub mod locale;
pub mod queue;
pub mod remote_events;

pub use client::{
    BoxedRemoteDisposer, CLIENT_REMOTE_SELECTION, ClientRemoteMount, DisposerFuture, INJECT,
    RemoteAssemblyError, RemoteContribution, RemoteContributionSelection, apply_client_assembly,
    mount_ordered, select_contributions,
};
pub use events::{
    AgentHandle, EmitEventError, EmitListener, EventListenerDisposer, ForwardedWaterfallRequest,
    HostEventRegistry, HostWaterfallError, WaterfallCall, WaterfallFuture, WaterfallListener,
    WaterfallNext, is_lossless_json_value,
};
pub use host::{
    ApiRemotesPlugin, ForwardedEventGateway, HOST_INJECT, forward_waterfall, host_home,
    register_forwarded_events, remote_event_source, resource_readers,
};
pub use locale::{ApiRemotesLocale, get as api_remotes_locale};
pub use queue::{RemoteEventQueue, RemoteEventStream};
pub use remote_events::{
    API_REMOTE_FORWARDED_EVENTS, ApiRemoteForwardedEvent, ForwardedEventEntry, ForwardedEventMode,
    ForwardedEventResource,
};
