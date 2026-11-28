//! Migration unit `u105a` for `packages/ptc-runtime/ptc-runtime-node`.
//!
//! This unit owns the process-boundary portions of the Node-backed PTC
//! compatibility runtime: lossless JSON wire encoding, exact outer-output byte
//! accounting, terminal-result validation, and bounded newline-delimited RPC
//! framing. The JavaScript evaluator itself remains behind the narrow Node
//! compatibility process; these host-side boundaries are native Rust.

pub mod birpc;
pub mod config;
pub mod control_channel;
pub mod execution_mode;
pub mod json_wire;
pub mod output_json;
pub mod output_ledger;
pub mod protocol;
pub mod rpc;
pub mod types;

pub use birpc::{
    BirpcMessage, decode_birpc_message, encode_call, encode_event, encode_rejection, encode_result,
    is_event_method,
};
pub use json_wire::{
    PtcImageWire, PtcJsonToken, PtcJsonWire, decode_ptc_json_wire, encode_ptc_json_wire,
    is_lossless_json,
};
pub use output_json::{
    json_string_bytes_up_to, json_value_bytes_up_to, truncate_json_string_bytes,
};
pub use output_ledger::OutputLedger;
pub use protocol::{
    BindingErrorClassDecl, BindingResult, PROGRAM_PROTOCOL_VERSION, ProgramBootData,
    ProgramNamespace, ProgramResult, ProgramTerminalError, ProgramTerminalErrorKind,
    ReadProgramResult, read_program_result,
};
pub use rpc::{
    RpcFailure, RpcFailureKind, RpcFrameDecoder, queued_output_within, serialize_rpc_message,
};
pub use types::{
    PtcImageAttachment, PtcImageDimensions, PtcJsonValue, PtcOutput, PtcProgramFormat,
    PtcRunFailure, PtcRunFailureKind, PtcRunResult,
};

pub use config::{
    ExecutionModeKind, LaunchConfig, ResolvedConfig, resolve_repl_scoped, validate_config,
};
pub use control_channel::{BirpcControl, BirpcHandler, ControlFailure};
pub use execution_mode::{
    ExecutionMode, OUTPUT_INSTRUCTIONS, RETAINED_STATE_INSTRUCTIONS, resolve_mode,
};
