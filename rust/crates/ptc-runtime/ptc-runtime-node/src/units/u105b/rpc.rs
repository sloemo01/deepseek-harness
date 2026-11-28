//! Newline-delimited birpc process control.
//!
//! `u105a` owns the implemented frame codec because bootstrap/output files
//! already depended on it. This unit exposes the process-RPC construction entry
//! required by `rpc.ts` without creating a second, potentially divergent wire
//! implementation.

use crate::units::u105a::{BirpcControl, BirpcHandler};
use tokio::io::{AsyncRead, AsyncWrite};

pub use crate::units::u105a::control_channel::ControlFailure;
pub use crate::units::u105a::rpc::{
    RpcFailure, RpcFailureKind, RpcFrameDecoder, queued_output_within, serialize_rpc_message,
};

/// Connect typed process methods over one control endpoint. Event dispatch is
/// represented by the handler's `event` flag; callers pass `call` for methods
/// requiring settlement and `notify` for the source's `eventNames` entries.
pub fn create_process_rpc<T>(
    stream: T,
    max_message_bytes: usize,
    handler: BirpcHandler,
) -> Result<BirpcControl, String>
where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    if max_message_bytes == 0 || max_message_bytes > 9_007_199_254_740_991 {
        return Err("invalid control message limit".into());
    }
    Ok(BirpcControl::connect(stream, max_message_bytes, handler))
}
