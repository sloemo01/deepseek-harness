//! Address parsing and serializable navigation state for the sidebar browser.

use dsh_ui_prelude::serde::{Deserialize, Serialize};
use url::Url;

/// Maximum accepted address length; this bounds persisted navigation state.
pub const MAX_BROWSER_URL_LENGTH: usize = 16 * 1024;

/// Protocol branch admitted by the browser allowlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserTargetKind {
    Https,
    Http,
}

/// A normalized browser navigation target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTarget {
    pub kind: BrowserTargetKind,
    pub url: String,
    pub title: String,
}

/// Why an address was refused before navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BrowserAddressFailure {
    Empty,
    Invalid,
    Protocol,
    Credentials,
    ApplicationOrigin,
}

impl BrowserAddressFailure {
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::Empty => "error.empty",
            Self::Invalid => "error.invalid",
            Self::Protocol => "error.protocol",
            Self::Credentials => "error.credentials",
            Self::ApplicationOrigin => "error.application-origin",
        }
    }
}

/// The TypeScript address bar's scheme test, including its Windows-drive carve-out.
fn has_explicit_scheme(input: &str) -> bool {
    let mut chars = input.char_indices().peekable();
    let Some((_, first)) = chars.peek().copied() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    let mut colon = None;
    for (index, ch) in input.char_indices() {
        if ch == ':' {
            colon = Some(index);
            break;
        }
        if index == 0 {
            continue;
        }
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-')) {
            return false;
        }
    }
    let Some(colon) = colon else {
        return false;
    };
    let rest = &input[colon + 1..];
    // `(?!\d+(?:[/?#]|$))`: localhost:3000 and C:3000 are authority-like, not schemes.
    let digits: usize = rest.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digits > 0 {
        let after = &rest[digits..];
        if after.is_empty()
            || after.starts_with('/')
            || after.starts_with('?')
            || after.starts_with('#')
        {
            return false;
        }
    }
    true
}

/// Parse one address-bar value into the fixed HTTP(S) allowlist.
///
/// Missing schemes become `https://`; userinfo, non-HTTP(S) schemes, malformed
/// input, overlong input, and the application origin are refused exactly as in
/// the TypeScript implementation.
pub fn parse_browser_address(
    input: &str,
    application_origin: Option<&str>,
) -> Result<BrowserTarget, BrowserAddressFailure> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(BrowserAddressFailure::Empty);
    }
    if trimmed.len() > MAX_BROWSER_URL_LENGTH {
        return Err(BrowserAddressFailure::Invalid);
    }
    let candidate = if has_explicit_scheme(trimmed) {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = Url::parse(&candidate).map_err(|_| BrowserAddressFailure::Invalid)?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(BrowserAddressFailure::Credentials);
    }
    let kind = match parsed.scheme() {
        "https" => BrowserTargetKind::Https,
        "http" => BrowserTargetKind::Http,
        _ => return Err(BrowserAddressFailure::Protocol),
    };
    if let Some(origin) = application_origin.filter(|origin| *origin != "null") {
        if let Ok(application) = Url::parse(origin) {
            if parsed.origin() == application.origin() {
                return Err(BrowserAddressFailure::ApplicationOrigin);
            }
        }
    }
    Ok(BrowserTarget {
        kind,
        url: parsed.to_string(),
        title: parsed.host_str().unwrap_or_default().to_owned(),
    })
}

/// One retained address.
pub type BrowserHistoryEntry = BrowserTarget;

/// Observability recorded for a controlled navigation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum BrowserNavigationStatus {
    Empty,
    Loading { revision: u64 },
    Known { revision: u64 },
    Unknown { revision: u64 },
}

/// Address refusal carried by existing browser-local records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum BrowserFailure {
    Address { reason: BrowserAddressFailure },
}

/// Serializable navigation record; providers retain the history they can restore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTabState {
    pub entries: Vec<BrowserHistoryEntry>,
    pub index: isize,
    pub request: Option<BrowserLoadRequest>,
    pub navigation: BrowserNavigationStatus,
    pub failure: Option<BrowserFailure>,
}

/// A generation-tagged controlled load request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserLoadRequest {
    pub revision: u64,
    pub target: BrowserTarget,
}

/// Read the selected address from a saved navigation record.
pub fn current_browser_target(state: Option<&BrowserTabState>) -> Option<&BrowserTarget> {
    let state = state?;
    if state.index < 0 {
        return None;
    }
    state.entries.get(state.index as usize)
}

/// Checkpoint an observed address without serializing native history.
pub fn browser_address_checkpoint(target: BrowserTarget, revision: u64) -> BrowserTabState {
    BrowserTabState {
        request: Some(BrowserLoadRequest {
            target: target.clone(),
            revision,
        }),
        entries: vec![target],
        index: 0,
        navigation: BrowserNavigationStatus::Known { revision },
        failure: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_refuses_oracle_cases() {
        let target = parse_browser_address("Example.COM/a b", None).unwrap();
        assert_eq!(target.kind, BrowserTargetKind::Https);
        assert_eq!(target.url, "https://example.com/a%20b");
        assert_eq!(target.title, "example.com");
        assert_eq!(
            parse_browser_address("http://localhost:3000", None)
                .unwrap()
                .kind,
            BrowserTargetKind::Http
        );
        assert_eq!(
            parse_browser_address("", None),
            Err(BrowserAddressFailure::Empty)
        );
        assert_eq!(
            parse_browser_address("https://u:p@example.com", None),
            Err(BrowserAddressFailure::Credentials)
        );
        assert_eq!(
            parse_browser_address("file:///tmp/a", None),
            Err(BrowserAddressFailure::Protocol)
        );
        assert_eq!(
            parse_browser_address("https://app.example", Some("https://app.example/settings")),
            Err(BrowserAddressFailure::ApplicationOrigin)
        );
    }
}
