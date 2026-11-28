//! Rust port of `packages/test-support/remote-mock` (unit `u078a`).
//!
//! Endpoint-named mock for Typert Remote traffic: unary answers and stream
//! scripts keyed by `<namespace>/<method>`, native endpoint spies, scripted
//! stream control, a carrier log, and the Connection carrier face.

pub mod log;
pub mod proxy;
pub mod remote_mock;
pub mod streams;
pub mod value;

#[cfg(test)]
mod tests;

pub use log::{
    CallRecord, LoggedCall, LoggedCallState, LoggedMiss, LoggedMissMode, LoggedStream,
    LoggedStreamState, MockLog, MockLogStore, StreamRecord,
};
pub use proxy::{
    CreatedRemoteNamespace, CreatedRemoteProxy, RemoteProxyMethod, create_remote_proxy,
};
pub use remote_mock::{
    EndpointMock, EndpointMode, HostFacts, OpenStreams, RemoteEndpointMock, RemoteMock,
    RemoteMockOptions, RemoteNamespace, RemoteProxy, RemoteTable, RpcCarrier, StreamEndpointMock,
    StreamFilter, StreamImplementation, UnaryAnswer, UnaryFuture, UnaryRule, UnaryRuleFn, args_of,
    unary_async, unary_sync,
};
pub use streams::{
    BoxedStream, ClientStream, ClientStreamIteration, HandleUplink, MockClientStream, MockStream,
    RemoteStreamHandle, ScriptFuture, SharedStream, StreamHandle, StreamItem, StreamScript,
    UplinkIteration, UplinkReader, frames, open_stream, stream_handle, stream_method,
    stream_script,
};
pub use value::{
    AbortController, AbortSignal, DynamicValue, MockError, is_remote_json_value,
    is_remote_uplink_item, ok, to_error,
};
