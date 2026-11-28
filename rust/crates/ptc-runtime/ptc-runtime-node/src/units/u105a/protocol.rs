//! Versioned host/program protocol vocabulary and terminal-result validation.

use serde::{Deserialize, Serialize};

use super::json_wire::{PtcJsonWire, decode_ptc_json_wire};
use super::types::{PtcJsonValue, PtcRunFailure, PtcRunFailureKind};

/// Wire revision required before the host dispatches program code.
pub const PROGRAM_PROTOCOL_VERSION: u32 = 5;

/// One binding's JSON value and optional host-authored inspection text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BindingResult {
    pub value: PtcJsonWire,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspection: Option<String>,
}

/// Error-constructor declaration injected into one namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingErrorClassDecl {
    pub name: String,
    pub member_name_property: String,
}

/// Namespace declaration for globals and callable names injected into a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramNamespace {
    pub global: String,
    pub names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_class: Option<BindingErrorClassDecl>,
}

/// Inputs for one program; host functions remain in the parent process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramBootData {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initialization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_format: Option<super::types::PtcProgramFormat>,
    pub retains_state: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discard_completion: Option<bool>,
    pub namespaces: Vec<ProgramNamespace>,
    pub max_output_bytes: usize,
}

/// Program completion; logs are delivered separately before this result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgramResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<PtcJsonWire>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ProgramTerminalError>,
}

/// Terminal error envelope accepted from the untrusted program process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramTerminalError {
    pub kind: ProgramTerminalErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProgramTerminalErrorKind {
    Exception,
    InvalidOutput,
    OutputLimit,
}

/// Decoded terminal result returned by [`read_program_result`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReadProgramResult {
    pub value: Option<PtcJsonValue>,
    pub error: Option<PtcRunFailure>,
    pub output_truncated: Option<bool>,
}

/// Decode a remote run result without trusting model-written control traffic.
/// Malformed envelopes are protocol errors (`Err`), while a structurally valid
/// but lossy completion becomes the program-level `invalid-output` failure.
pub fn read_program_result(result: &ProgramResult) -> Result<ReadProgramResult, &'static str> {
    let output_truncated = result.output_truncated.filter(|value| *value);
    if let Some(error) = &result.error {
        let kind = match error.kind {
            ProgramTerminalErrorKind::Exception => PtcRunFailureKind::Exception,
            ProgramTerminalErrorKind::InvalidOutput => PtcRunFailureKind::InvalidOutput,
            ProgramTerminalErrorKind::OutputLimit => PtcRunFailureKind::OutputLimit,
        };
        return Ok(ReadProgramResult {
            value: None,
            error: Some(PtcRunFailure {
                kind,
                message: error.message.clone(),
            }),
            output_truncated,
        });
    }
    let Some(wire) = &result.value else {
        return Ok(ReadProgramResult {
            value: None,
            error: None,
            output_truncated,
        });
    };
    match decode_ptc_json_wire(wire, None) {
        Some(value) => Ok(ReadProgramResult {
            value: Some(value),
            error: None,
            output_truncated,
        }),
        None => Ok(ReadProgramResult {
            value: None,
            error: Some(PtcRunFailure {
                kind: PtcRunFailureKind::InvalidOutput,
                message: "program completion must be lossless JSON".into(),
            }),
            output_truncated,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u105a::json_wire::encode_ptc_json_wire;
    use serde_json::json;

    #[test]
    fn valid_wire_completion_decodes_to_json() {
        let value = json!({"x": [1, null]});
        let result = ProgramResult {
            value: Some(encode_ptc_json_wire(&value, None).unwrap()),
            output_truncated: None,
            error: None,
        };
        assert_eq!(read_program_result(&result).unwrap().value, Some(value));
    }

    #[test]
    fn terminal_error_preserves_kind_and_message() {
        let result = ProgramResult {
            value: None,
            output_truncated: Some(true),
            error: Some(ProgramTerminalError {
                kind: ProgramTerminalErrorKind::OutputLimit,
                message: "too large".into(),
            }),
        };
        let decoded = read_program_result(&result).unwrap();
        assert_eq!(decoded.error.unwrap().kind, PtcRunFailureKind::OutputLimit);
        assert_eq!(decoded.output_truncated, Some(true));
    }
}
