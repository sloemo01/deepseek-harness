//! Transport factory facts: stdio child environment and config-discriminated
//! transport construction inputs.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use dsh_subprocess_subprocess::units::u111c::{merge_child_env, scrubbed_parent_env};

use super::super::u106a::{Config, StreamableHttpTransport};

/// The subprocess seam's scrubbed parent env plus the spec's explicit env.
///
/// Explicit entries win exactly like `{ ...scrubbedParentEnv(), ...extra }`.
pub fn build_child_env(extra: &BTreeMap<String, String>) -> BTreeMap<OsString, OsString> {
    merge_child_env(
        scrubbed_parent_env(),
        extra
            .iter()
            .map(|(key, value)| (OsString::from(key), Some(OsString::from(value)))),
    )
}

/// Unstarted stdio transport specification consumed by the native process transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdioTransportSpec {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<OsString, OsString>,
    pub cwd: PathBuf,
}

/// Streamable HTTP construction inputs. OAuth fetch/auth behavior is deliberately
/// carried as facade fields because the TypeScript SDK transport object does not
/// exist in the native workspace yet.
#[derive(Clone)]
pub struct StreamableHttpTransportSpec {
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub oauth: Option<Arc<dyn StreamableOAuthTransport>>,
}

/// Passive OAuth transport behavior expected by Streamable HTTP.
///
/// INTEGRATION POINT: implement this over the OAuth credential seam when
/// `oauth-credentials` lands. `authorization_value` must be a fresh `Bearer …`
/// header value for each request, and `refresh_after_unauthorized` serializes
/// refresh through the bound grant exactly once per rejected response binding.
pub trait StreamableOAuthTransport: Send + Sync {
    fn authorization_value(&self) -> Result<String, String>;
    fn refresh_after_unauthorized(&self, authorization_value: &str) -> Result<(), String>;
}

/// Config-discriminated unstarted transport specification.
#[derive(Clone)]
pub enum McpTransportSpec {
    Stdio(StdioTransportSpec),
    StreamableHttp(StreamableHttpTransportSpec),
}

/// Create an unstarted transport specification from resolved plugin config.
pub fn create_transport_spec(
    config: &Config,
    oauth: Option<Arc<dyn StreamableOAuthTransport>>,
) -> McpTransportSpec {
    match config {
        Config::Stdio(config) => McpTransportSpec::Stdio(StdioTransportSpec {
            command: config.command.clone(),
            args: config.args.clone(),
            env: build_child_env(&config.env),
            cwd: PathBuf::from(&config.cwd),
        }),
        Config::StreamableHttp(config) => {
            McpTransportSpec::StreamableHttp(StreamableHttpTransportSpec {
                url: config.url.clone(),
                headers: config.headers.clone(),
                oauth,
            })
        }
    }
}

/// Backward-compatible convenience for callers that need the non-OAuth HTTP
/// transport primitive implemented in `u106a`.
pub fn create_streamable_http_transport(
    url: impl Into<String>,
    headers: BTreeMap<String, String>,
) -> StreamableHttpTransport {
    StreamableHttpTransport::new(url, headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_child_env_wins_over_scrubbed_parent() {
        let key = "PATH";
        let env = build_child_env(&BTreeMap::from([(key.into(), "explicit".into())]));
        assert_eq!(
            env.get(&OsString::from(key)).and_then(|v| v.to_str()),
            Some("explicit")
        );
    }
}
