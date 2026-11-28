//! Typed `plugin_market` tool failures converted from the market service's Remote failures.
//!
//! Ported from `packages/boot/plugin-market/src/error.ts`.

use std::borrow::Cow;
use std::fmt;

/// Every `PluginMarketError` code.
pub const PLUGIN_MARKET_ERROR_CODES: [&str; 6] = [
    "PLUGIN_MARKET_INDEX_NOT_FOUND",
    "PLUGIN_MARKET_INVALID_INDEX_URL",
    "PLUGIN_MARKET_FETCH_FAILED",
    "PLUGIN_MARKET_INVALID_INDEX",
    "PLUGIN_MARKET_PLUGIN_NOT_FOUND",
    "PLUGIN_MARKET_FAILED",
];

/// One `PluginMarketError` code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginMarketErrorCode {
    /// The URL is not a configured index source; call `list_indexes`.
    IndexNotFound,
    /// A configured index URL is invalid; only the user can fix the source.
    InvalidIndexUrl,
    /// The index could not be fetched (network, timeout, redirect, status, or size).
    FetchFailed,
    /// The fetched index document is invalid.
    InvalidIndex,
    /// The index lists no plugin with the requested name.
    PluginNotFound,
    /// Any other market failure.
    Failed,
}

impl PluginMarketErrorCode {
    /// The wire code string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IndexNotFound => "PLUGIN_MARKET_INDEX_NOT_FOUND",
            Self::InvalidIndexUrl => "PLUGIN_MARKET_INVALID_INDEX_URL",
            Self::FetchFailed => "PLUGIN_MARKET_FETCH_FAILED",
            Self::InvalidIndex => "PLUGIN_MARKET_INVALID_INDEX",
            Self::PluginNotFound => "PLUGIN_MARKET_PLUGIN_NOT_FOUND",
            Self::Failed => "PLUGIN_MARKET_FAILED",
        }
    }

    /// Parse a wire code string.
    pub fn from_str(code: &str) -> Option<Self> {
        Some(match code {
            "PLUGIN_MARKET_INDEX_NOT_FOUND" => Self::IndexNotFound,
            "PLUGIN_MARKET_INVALID_INDEX_URL" => Self::InvalidIndexUrl,
            "PLUGIN_MARKET_FETCH_FAILED" => Self::FetchFailed,
            "PLUGIN_MARKET_INVALID_INDEX" => Self::InvalidIndex,
            "PLUGIN_MARKET_PLUGIN_NOT_FOUND" => Self::PluginNotFound,
            "PLUGIN_MARKET_FAILED" => Self::Failed,
            _ => return None,
        })
    }
}

impl fmt::Display for PluginMarketErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A coded harness-style error with an optional cause chain.
#[derive(Debug)]
pub struct HarnessError {
    /// Machine-readable error code.
    pub code: Cow<'static, str>,
    /// Human-readable message.
    pub message: String,
    /// The failure this one was converted from, when there is one.
    pub cause: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for HarnessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn std::error::Error + 'static))
    }
}

/// Typed `plugin_market` failure; `code` is one of [`PLUGIN_MARKET_ERROR_CODES`].
#[derive(Debug)]
pub struct PluginMarketError {
    /// The typed code.
    pub code: PluginMarketErrorCode,
    /// Human-readable message.
    pub message: String,
    /// The failure this one was converted from, when there is one.
    pub cause: Option<Box<dyn std::error::Error + Send + Sync>>,
}

impl PluginMarketError {
    /// Build one typed failure.
    pub fn new(
        message: impl Into<String>,
        code: PluginMarketErrorCode,
        cause: Option<Box<dyn std::error::Error + Send + Sync>>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            cause,
        }
    }
}

impl fmt::Display for PluginMarketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for PluginMarketError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn std::error::Error + 'static))
    }
}

/// Remote failure codes `search` and `entry` reject with for a query the tool already validated.
fn remote_code_mapping(remote_code: &str) -> Option<PluginMarketErrorCode> {
    Some(match remote_code {
        "plugin-market/unknown-index" => PluginMarketErrorCode::IndexNotFound,
        "plugin-market/invalid-index-url" => PluginMarketErrorCode::InvalidIndexUrl,
        "plugin-market/fetch-failed" => PluginMarketErrorCode::FetchFailed,
        "plugin-market/invalid-index" => PluginMarketErrorCode::InvalidIndex,
        _ => return None,
    })
}

/// A failure observed by the tool layer, either already coded or not.
pub enum ObservedError {
    /// A harness-coded failure with its original error retained as cause material.
    Coded(HarnessError),
    /// Any other failure; only its message survives.
    Plain(String),
}

/// Convert a market failure for the tool registry.
///
/// A market Remote failure with one of the codes `search` and `entry` reject with keeps its message
/// and becomes the matching code with the Remote failure as `cause`; any other coded failure keeps
/// its identity; anything else is `PLUGIN_MARKET_FAILED`.
pub fn plugin_market_tool_error(error: ObservedError) -> HarnessError {
    match error {
        ObservedError::Coded(coded) => match remote_code_mapping(coded.code.as_ref()) {
            None => coded,
            Some(code) => HarnessError {
                code: Cow::Borrowed(code.as_str()),
                message: coded.message.clone(),
                cause: Some(Box::new(coded)),
            },
        },
        ObservedError::Plain(message) => HarnessError {
            code: Cow::Borrowed(PluginMarketErrorCode::Failed.as_str()),
            message: message.clone(),
            cause: Some(Box::new(PlainError(message))),
        },
    }
}

/// A plain message-only error used as a cause.
#[derive(Debug)]
struct PlainError(String);

impl fmt::Display for PlainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlainError {}
