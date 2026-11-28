//! Native SDK client process with JSON-RPC 2.0 over newline-delimited stdio.

mod process;
mod transport;

pub use process::{SdkConfig, SdkProcess};
pub use transport::{Client, IncomingRequest, Notification, RequestId, SdkError};
