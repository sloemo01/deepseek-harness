//! Tag-safe JSON serialization for the model-visible reference envelope.

use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::Value;

/// Serialize JSON while preventing source data from spelling an XML-like
/// opening tag. The parse result is unchanged and the serialized data contains
/// no literal `<`.
pub fn stringify_tag_safe_json<T: Serialize>(
    value: &T,
) -> Result<String, dsh_prelude::serde_json::Error> {
    dsh_prelude::serde_json::to_string(value).map(|serialized| serialized.replace('<', "\\u003c"))
}

/// Value-specialized infallible form used internally after data has crossed the
/// JSON boundary.
pub fn stringify_tag_safe_json_value(value: &Value) -> String {
    // serde_json::Value is always serializable.
    dsh_prelude::serde_json::to_string(value)
        .expect("serde_json::Value serialization is infallible")
        .replace('<', "\\u003c")
}
