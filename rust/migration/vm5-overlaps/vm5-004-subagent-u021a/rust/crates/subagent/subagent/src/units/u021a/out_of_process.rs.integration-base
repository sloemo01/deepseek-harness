//! Narrow JSON-lines protocol for out-of-process legacy compatibility workers.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SubagentWorkerRequest {
    Start {
        id: String,
        goal: String,
        preset: Option<String>,
        activation: Option<Value>,
    },
    Steer {
        id: String,
        message: String,
    },
    Cancel {
        id: String,
        reason: Option<String>,
    },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SubagentWorkerEvent {
    Ready,
    Output {
        id: String,
        chunk: Value,
    },
    Done {
        id: String,
        result: Option<Value>,
    },
    Failed {
        id: String,
        code: String,
        message: String,
    },
}

pub fn encode_request(request: &SubagentWorkerRequest) -> Result<String, String> {
    serde_json::to_string(request)
        .map(|line| format!("{line}\n"))
        .map_err(|error| error.to_string())
}

pub fn decode_event(line: &str) -> Result<SubagentWorkerEvent, String> {
    serde_json::from_str(line.trim()).map_err(|error| format!("invalid worker event: {error}"))
}

/// Process management seam. Implementations own spawn, stdin/stdout framing,
/// cancellation kill escalation, and exit diagnostics.
#[async_trait]
pub trait SubagentWorkerProcess: Send {
    async fn send(&mut self, request: SubagentWorkerRequest) -> Result<(), String>;
    async fn recv(&mut self) -> Result<Option<SubagentWorkerEvent>, String>;
    async fn close(&mut self) -> Result<(), String>;
}
