//! Frames exchanged by a shell process worker and its host.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Output stream selector, exactly as structured-cloned by the oracle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellOutputStream {
    Stdout,
    Stderr,
}

/// Filesystem operations a process worker can ask its host to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilesystemOperation {
    #[serde(rename = "stat")]
    Stat,
    #[serde(rename = "list")]
    List,
    #[serde(rename = "readText")]
    ReadText,
    #[serde(rename = "writeText")]
    WriteText,
    #[serde(rename = "mkdir")]
    Mkdir,
    #[serde(rename = "remove")]
    Remove,
    #[serde(rename = "rename")]
    Rename,
}

/// Node-shaped failure fragment surviving a process boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilesystemFailure {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

/// Everything the host sends to a process worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ToProcessFrame {
    #[serde(rename = "shell-start")]
    ShellStart {
        #[serde(skip_serializing_if = "Option::is_none")]
        script: Option<String>,
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        stdin: String,
    },
    #[serde(rename = "shell-signal")]
    ShellSignal,
    #[serde(rename = "fs-reply")]
    FilesystemReply {
        id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        failure: Option<FilesystemFailure>,
    },
}

/// Everything a process worker sends to its host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum FromProcessFrame {
    #[serde(rename = "shell-out")]
    ShellOutput {
        stream: ShellOutputStream,
        text: String,
    },
    #[serde(rename = "shell-exit")]
    ShellExit { code: i32 },
    #[serde(rename = "fs-call")]
    FilesystemCall {
        id: u64,
        op: FilesystemOperation,
        args: Vec<Value>,
    },
}

/// Whether a raw message payload starts a shell process.
pub fn is_shell_start_frame(data: &Value) -> bool {
    data.as_object()
        .and_then(|object| object.get("t"))
        .is_some_and(|tag| tag == "shell-start")
}

/// Parse and validate a start frame. Shape errors are ordinary serde errors,
/// exactly the boundary validation missing from structured cloning in the TS runtime.
pub fn parse_shell_start_frame(data: &Value) -> Result<ToProcessFrame, serde_json::Error> {
    serde_json::from_value(data.clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn frame_wire_shape() {
        let frame = ToProcessFrame::ShellStart {
            script: None,
            argv: vec!["sh".into()],
            cwd: "/dsh".into(),
            env: HashMap::from([("HOME".into(), "/dsh/home".into())]),
            stdin: String::new(),
        };
        let value = serde_json::to_value(&frame).unwrap();
        assert_eq!(value["t"], "shell-start");
        assert!(value.get("script").is_none());
        assert!(is_shell_start_frame(&value));
        assert!(!is_shell_start_frame(&json!({"t":"shell-signal"})));
        assert!(!is_shell_start_frame(&Value::Null));
    }
}
