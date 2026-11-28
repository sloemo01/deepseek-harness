//! Product attribution and RFC 9110 user-agent construction.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AttributionIdentity {
    pub product: String,
    pub version: String,
    pub url: String,
    pub suffix: Option<String>,
}

impl Default for AttributionIdentity {
    fn default() -> Self {
        Self {
            product: "deepseek-harness".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            url: "https://github.com/deepseek-ai/deepseek-harness".into(),
            suffix: std::env::var("DSH_USER_AGENT_SUFFIX")
                .ok()
                .filter(|suffix| valid_product_token(suffix)),
        }
    }
}

/// RFC 9110 product token: one or more token characters excluding separators.
pub fn valid_product_token(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '!' | '#'
                        | '$'
                        | '%'
                        | '&'
                        | '\''
                        | '*'
                        | '+'
                        | '-'
                        | '.'
                        | '^'
                        | '_'
                        | '`'
                        | '|'
                        | '~'
                )
        })
}

/// Exact `product/version (+url)[ suffix]` header value.
pub fn attribution_user_agent(identity: &AttributionIdentity) -> String {
    let base = format!(
        "{}/{} (+{})",
        identity.product, identity.version, identity.url
    );
    match &identity.suffix {
        Some(suffix) if valid_product_token(suffix) => format!("{base} {suffix}"),
        _ => base,
    }
}
