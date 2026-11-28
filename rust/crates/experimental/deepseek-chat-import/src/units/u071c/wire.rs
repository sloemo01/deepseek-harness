//! Exact browser-safe wire types and validation for the import upload protocol.

use dsh_prelude::serde::de::Error as DeError;
use dsh_prelude::serde::ser::{Error as SerError, SerializeMap};
use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};
use dsh_prelude::serde_json::Value;

/// Browser-relative archive upload route resolved against the page/base URL.
pub const UPLOAD_ROUTE: &str = "api/deepseek-chat-import/archive";
/// Absolute API path used by the Host route.
pub const UPLOAD_PATH: &str = "/api/deepseek-chat-import/archive";

/// Why an import stopped as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeepseekChatImportFailureReason {
    TooLarge,
    UnreadableArchive,
    MissingManifest,
    MissingIndex,
    UnsupportedVersion,
    NoConversations,
    WorkspaceNotFound,
    Busy,
}

/// One conversation that was not imported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeepseekChatImportSkip {
    #[serde(rename = "conversationId")]
    pub conversation_id: String,
    pub title: Option<String>,
    pub reason: String,
}

/// Summary of one completed import.
#[derive(Clone, Debug, PartialEq)]
pub struct DeepseekChatImportResult {
    pub workspace_id: String,
    pub workspace_path: String,
    pub session_ids: Vec<String>,
    /// TypeScript `number`; the protocol semantic is an integer count, while
    /// validation intentionally accepts every JSON number exactly as the oracle does.
    pub conversation_count: f64,
    pub omitted_by_limit: f64,
    pub skipped: Vec<DeepseekChatImportSkip>,
}

/// Import limits the client checks before uploading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepseekChatImportLimits {
    #[serde(rename = "maxUploadBytes")]
    pub max_upload_bytes: u64,
}

/// Final outcome of one upload.
#[derive(Clone, Debug, PartialEq)]
pub enum DeepseekChatImportResponse {
    Ok { value: DeepseekChatImportResult },
    Err { error: DeepseekChatImportErrorBody },
}

impl DeepseekChatImportResponse {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeepseekChatImportErrorBody {
    pub reason: DeepseekChatImportFailureReason,
    pub message: String,
}

/// One line of the route's `application/x-ndjson` answer.
#[derive(Clone, Debug, PartialEq)]
pub enum DeepseekChatImportLine {
    Progress { done: f64, total: f64 },
    Outcome { outcome: DeepseekChatImportResponse },
}

struct JsonNumber(f64);

impl Serialize for JsonNumber {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if self.0.is_finite() && self.0.fract() == 0.0 {
            if self.0 >= 0.0 && self.0 <= u64::MAX as f64 {
                return serializer.serialize_u64(self.0 as u64);
            }
            if self.0 >= i64::MIN as f64 && self.0 <= i64::MAX as f64 {
                return serializer.serialize_i64(self.0 as i64);
            }
        }
        if !self.0.is_finite() {
            return Err(S::Error::custom("JSON numbers must be finite"));
        }
        serializer.serialize_f64(self.0)
    }
}

impl Serialize for DeepseekChatImportResult {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(6))?;
        map.serialize_entry("workspaceId", &self.workspace_id)?;
        map.serialize_entry("workspacePath", &self.workspace_path)?;
        map.serialize_entry("sessionIds", &self.session_ids)?;
        map.serialize_entry("conversationCount", &JsonNumber(self.conversation_count))?;
        map.serialize_entry("omittedByLimit", &JsonNumber(self.omitted_by_limit))?;
        map.serialize_entry("skipped", &self.skipped)?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for DeepseekChatImportResult {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        result_of(&value).ok_or_else(|| D::Error::custom("invalid DeepSeek chat import result"))
    }
}

impl Serialize for DeepseekChatImportResponse {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(2))?;
        match self {
            Self::Ok { value } => {
                map.serialize_entry("ok", &true)?;
                map.serialize_entry("value", value)?;
            }
            Self::Err { error } => {
                map.serialize_entry("ok", &false)?;
                map.serialize_entry("error", error)?;
            }
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for DeepseekChatImportResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        response_of(&value).ok_or_else(|| D::Error::custom("invalid DeepSeek chat import response"))
    }
}

impl Serialize for DeepseekChatImportLine {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Progress { done, total } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("type", "progress")?;
                map.serialize_entry("done", &JsonNumber(*done))?;
                map.serialize_entry("total", &JsonNumber(*total))?;
                map.end()
            }
            Self::Outcome { outcome } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("type", "outcome")?;
                map.serialize_entry("outcome", outcome)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for DeepseekChatImportLine {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        line_of(&value).ok_or_else(|| D::Error::custom("invalid DeepSeek chat import line"))
    }
}

fn is_object(value: &Value) -> bool {
    value.is_object()
}

fn is_reason(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some(
            "too-large"
                | "unreadable-archive"
                | "missing-manifest"
                | "missing-index"
                | "unsupported-version"
                | "no-conversations"
                | "workspace-not-found"
                | "busy"
        )
    )
}

fn reason_of(value: &str) -> DeepseekChatImportFailureReason {
    match value {
        "too-large" => DeepseekChatImportFailureReason::TooLarge,
        "unreadable-archive" => DeepseekChatImportFailureReason::UnreadableArchive,
        "missing-manifest" => DeepseekChatImportFailureReason::MissingManifest,
        "missing-index" => DeepseekChatImportFailureReason::MissingIndex,
        "unsupported-version" => DeepseekChatImportFailureReason::UnsupportedVersion,
        "no-conversations" => DeepseekChatImportFailureReason::NoConversations,
        "workspace-not-found" => DeepseekChatImportFailureReason::WorkspaceNotFound,
        "busy" => DeepseekChatImportFailureReason::Busy,
        _ => unreachable!("is_reason guards reason_of"),
    }
}

fn is_skip(value: &Value) -> bool {
    is_object(value)
        && value.get("conversationId").is_some_and(Value::is_string)
        && value
            .get("title")
            .is_some_and(|title| title.is_null() || title.is_string())
        && value.get("reason").is_some_and(Value::is_string)
}

fn skip_of(value: &Value) -> Option<DeepseekChatImportSkip> {
    if !is_skip(value) {
        return None;
    }
    Some(DeepseekChatImportSkip {
        conversation_id: value.get("conversationId")?.as_str()?.to_owned(),
        title: value
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_owned),
        reason: value.get("reason")?.as_str()?.to_owned(),
    })
}

/// Validate and project one import result object.
pub fn result_of(value: &Value) -> Option<DeepseekChatImportResult> {
    if !is_object(value) {
        return None;
    }
    let session_ids = value.get("sessionIds")?.as_array()?;
    if !session_ids.iter().all(Value::is_string) {
        return None;
    }
    let skipped = value.get("skipped")?.as_array()?;
    if !skipped.iter().all(is_skip) {
        return None;
    }
    Some(DeepseekChatImportResult {
        workspace_id: value.get("workspaceId")?.as_str()?.to_owned(),
        workspace_path: value.get("workspacePath")?.as_str()?.to_owned(),
        session_ids: session_ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        conversation_count: value.get("conversationCount")?.as_f64()?,
        omitted_by_limit: value.get("omittedByLimit")?.as_f64()?,
        skipped: skipped.iter().filter_map(skip_of).collect(),
    })
}

/// Validate one decoded outcome. Invalid protocol values return `None` rather than throwing.
pub fn response_of(value: &Value) -> Option<DeepseekChatImportResponse> {
    if !is_object(value) {
        return None;
    }
    match value.get("ok") {
        Some(Value::Bool(true)) => {
            result_of(value.get("value")?).map(|value| DeepseekChatImportResponse::Ok { value })
        }
        Some(Value::Bool(false)) => {
            let error = value.get("error")?;
            if !is_object(error)
                || !error.get("reason").is_some_and(is_reason)
                || !error.get("message").is_some_and(Value::is_string)
            {
                return None;
            }
            Some(DeepseekChatImportResponse::Err {
                error: DeepseekChatImportErrorBody {
                    reason: reason_of(error.get("reason")?.as_str()?),
                    message: error.get("message")?.as_str()?.to_owned(),
                },
            })
        }
        _ => None,
    }
}

/// Validate one decoded NDJSON line.
pub fn line_of(value: &Value) -> Option<DeepseekChatImportLine> {
    if !is_object(value) {
        return None;
    }
    match value.get("type")?.as_str()? {
        "progress" => Some(DeepseekChatImportLine::Progress {
            done: value.get("done")?.as_f64()?,
            total: value.get("total")?.as_f64()?,
        }),
        "outcome" => response_of(value.get("outcome")?)
            .map(|outcome| DeepseekChatImportLine::Outcome { outcome }),
        _ => None,
    }
}

/// Decode one answer line; `None` marks non-JSON or a valid JSON value outside the protocol.
pub fn parse_line(text: &str) -> Option<DeepseekChatImportLine> {
    let value: Value = dsh_prelude::serde_json::from_str(text).ok()?;
    line_of(&value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_exact_success_outcome() {
        let line = parse_line(
            r#"{"type":"outcome","outcome":{"ok":true,"value":{"workspaceId":"w","workspacePath":"/w","sessionIds":["s"],"conversationCount":1,"omittedByLimit":0,"skipped":[]}}}"#,
        );
        assert!(matches!(
            line,
            Some(DeepseekChatImportLine::Outcome {
                outcome: DeepseekChatImportResponse::Ok { .. }
            })
        ));
    }

    #[test]
    fn rejects_boolean_ok_strings_and_unknown_reasons() {
        let value = json!({"ok":"false","error":{"reason":"busy","message":"x"}});
        assert_eq!(response_of(&value), None);
        let value = json!({"ok":false,"error":{"reason":"other","message":"x"}});
        assert_eq!(response_of(&value), None);
    }

    #[test]
    fn accepts_numbers_like_typescript_typeof_number() {
        let line = parse_line(r#"{"type":"progress","done":1.5,"total":-2}"#);
        assert_eq!(
            line,
            Some(DeepseekChatImportLine::Progress {
                done: 1.5,
                total: -2.0
            })
        );
    }

    #[test]
    fn serializes_boolean_ok_not_tag_strings() {
        let response = DeepseekChatImportResponse::Err {
            error: DeepseekChatImportErrorBody {
                reason: DeepseekChatImportFailureReason::Busy,
                message: "busy".into(),
            },
        };
        let value = dsh_prelude::serde_json::to_value(response).unwrap();
        assert_eq!(
            value,
            json!({"ok":false,"error":{"reason":"busy","message":"busy"}})
        );
    }

    #[test]
    fn missing_skip_title_is_invalid_but_null_is_valid() {
        assert!(!is_skip(&json!({"conversationId":"c","reason":"r"})));
        assert!(is_skip(
            &json!({"conversationId":"c","title":null,"reason":"r"})
        ));
    }
}
