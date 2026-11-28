//! Keyless mock LLM HTTP server scenarios and CLI-owned lifecycle.

use std::collections::HashMap;
use std::net::TcpListener;

use dsh_prelude::serde_json::Value as JsonValue;

/// One scripted completion answer, keyed to the exact provider-shaped request.
#[derive(Debug, Clone, PartialEq)]
pub struct MockCompletionRule {
    pub match_path: String,
    pub request_contains: Option<String>,
    pub chunks: Vec<JsonValue>,
    pub status: u16,
}

/// Replay-only server configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct MockLlmServerConfig {
    pub host: String,
    pub port: u16,
    pub rules: Vec<MockCompletionRule>,
    pub require_authorization: bool,
}

impl Default for MockLlmServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 0,
            rules: Vec::new(),
            require_authorization: true,
        }
    }
}

/// Allocate an ephemeral loopback port, close it, and return it. The server owner
/// rebinds immediately; tests use the same OS-provided allocation contract.
pub fn allocate_loopback_port() -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

/// Match one request path/body against ordered rules. First exact path rule wins;
/// absent body restrictions match every request.
pub fn match_mock_completion<'a>(
    rules: &'a [MockCompletionRule],
    path: &str,
    body: &str,
) -> Option<&'a MockCompletionRule> {
    rules.iter().find(|rule| {
        rule.match_path == path
            && rule
                .request_contains
                .as_deref()
                .is_none_or(|needle| body.contains(needle))
    })
}

/// Parse command-line key/value options used by the standalone mock-server bin.
pub fn parse_mock_server_args(args: &[String]) -> Result<HashMap<String, String>, String> {
    let mut options = HashMap::new();
    let mut index = 0;
    while index < args.len() {
        let Some(key) = args[index].strip_prefix("--") else {
            return Err(format!("unexpected positional argument {}", args[index]));
        };
        if key.is_empty() {
            return Err("empty option name".into());
        }
        index += 1;
        if index >= args.len() {
            return Err(format!("missing value for --{key}"));
        }
        options.insert(key.to_string(), args[index].clone());
        index += 1;
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn rules_match_path_and_body() {
        let rules = [MockCompletionRule {
            match_path: "/v1/chat/completions".into(),
            request_contains: Some("hello".into()),
            chunks: vec![json!({"x":1})],
            status: 200,
        }];
        assert!(match_mock_completion(&rules, "/v1/chat/completions", "say hello").is_some());
        assert!(match_mock_completion(&rules, "/v1/chat/completions", "bye").is_none());
    }
    #[test]
    fn args_require_values() {
        assert_eq!(
            parse_mock_server_args(&["--port".into(), "1".into()]).unwrap()["port"],
            "1"
        );
        assert!(parse_mock_server_args(&["--port".into()]).is_err());
    }
}
