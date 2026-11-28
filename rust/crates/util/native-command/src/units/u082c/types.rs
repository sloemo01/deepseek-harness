//! Browser-safe metadata for native file associations.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::Value;

use super::runner::NativeCommandError;

/// Environment variable map matching the string-valued part of `process.env`.
pub type ProcessEnv = BTreeMap<String, String>;

/// One OS-registered application capable of opening the requested file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFileApplication {
    /// OS application identifier; callers must revalidate it against the file's
    /// current handlers before opening.
    pub id: String,
    pub name: String,
    pub default: bool,
    /// PNG or SVG data URL, or null when the desktop supplies no icon.
    pub icon: Option<String>,
}

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(*chunk.get(1).unwrap_or(&0));
        let third = u32::from(*chunk.get(2).unwrap_or(&0));
        let value = (first << 16) | (second << 8) | third;
        output.push(ALPHABET[((value >> 18) & 63) as usize] as char);
        output.push(ALPHABET[((value >> 12) & 63) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn valid_icon_data_url(icon: &str) -> bool {
    let Some(encoded) = icon
        .strip_prefix("data:image/png;base64,")
        .or_else(|| icon.strip_prefix("data:image/svg+xml;base64,"))
    else {
        return false;
    };
    !encoded.is_empty()
        && encoded
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}

fn invalid_list() -> NativeCommandError {
    NativeCommandError::invalid("Invalid native application list")
}

fn invalid_entry() -> NativeCommandError {
    NativeCommandError::invalid("Invalid native application entry")
}

/// Validate file association metadata received from a native process or an
/// authenticated Host. Malformed entries and unsupported icon URLs are errors.
pub fn parse_native_file_applications(
    value: &Value,
) -> Result<Vec<NativeFileApplication>, NativeCommandError> {
    let Value::Array(entries) = value else {
        return Err(invalid_list());
    };
    let mut applications = Vec::with_capacity(entries.len());
    for entry in entries {
        let Value::Object(object) = entry else {
            return Err(invalid_entry());
        };
        let (Some(id), Some(name), Some(default), Some(icon)) = (
            object.get("id"),
            object.get("name"),
            object.get("default"),
            object.get("icon"),
        ) else {
            return Err(invalid_entry());
        };
        let Some(id) = id.as_str().filter(|id| !id.is_empty()) else {
            return Err(invalid_entry());
        };
        let Some(name) = name.as_str() else {
            return Err(invalid_entry());
        };
        let Some(default) = default.as_bool() else {
            return Err(invalid_entry());
        };
        let icon = if icon.is_null() {
            None
        } else if let Some(icon) = icon.as_str().filter(|icon| valid_icon_data_url(icon)) {
            Some(icon.to_string())
        } else {
            return Err(invalid_entry());
        };
        applications.push(NativeFileApplication {
            id: id.to_string(),
            name: name.to_string(),
            default,
            icon,
        });
    }
    Ok(applications)
}

#[cfg(test)]
mod tests {
    use dsh_prelude::serde_json::json;

    use super::*;

    #[test]
    fn validates_entries_and_icons() {
        let value = json!([{"id":"/a","name":"A","default":true,"icon":null}]);
        assert_eq!(parse_native_file_applications(&value).unwrap()[0].id, "/a");
        for value in [
            json!({}),
            json!([null]),
            json!([{"id":1}]),
            json!([{"id":"","name":"A","default":false,"icon":null}]),
            json!([{"id":"/a","name":"A","default":false,"icon":"javascript:alert(1)"}]),
        ] {
            assert!(parse_native_file_applications(&value).is_err());
        }
    }
}
