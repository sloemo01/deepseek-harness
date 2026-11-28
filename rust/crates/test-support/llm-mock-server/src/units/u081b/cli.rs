//! Dependency-free CLI parsing for the standalone mock LLM server, ported
//! from `packages/test-support/llm-mock-server/src/cli.ts` and the process
//! wrapper in `src/bin.ts`.

use std::collections::HashMap;
use std::sync::Arc;

use dsh_prelude::serde_json::{self, json};
use dsh_prelude::tokio::time::{Duration, sleep};

use super::{
    MAX_MOCK_LLM_TIMER_DELAY_MS, MOCK_LLM_BEHAVIORS, MockLlmServerEvent, MockLlmServerOptions,
    start_mock_llm_server,
};

/// Listener lifecycle behavior understood only by the standalone CLI.
pub const CONNECTION_REFUSED_BEHAVIOR: &str = "connection_refused";

const DEFAULT_LISTEN_DELAY_MS: u64 = 750;

/// Command usage written for `--help` and invalid arguments.
pub const MOCK_LLM_CLI_USAGE: &str = "Usage: dsh-llm-mock-server [options]

Required:
  --sequence <a,b,...>       Ordered behaviors; connection_refused is allowed first

Listener:
  --host <host>              Default 127.0.0.1
  --port <port>              Default 8000; required and nonzero for connection_refused
  --api-key <token>          Validate exact Bearer token when present
  --listen-delay-ms <ms>     Unavailable interval (default 750 with connection_refused)
  --repeat-last              Repeat the final request behavior after exhaustion
  --seed <uint32>            Reproduce random selections
  --random-weights <a=n,...> Relative weights for concrete behaviors

Response:
  --success-text <text>
  --partial-text <text>
  --reasoning-text <text>
  --chunk-size <count>
  --chunk-delay-ms <ms>
  --disconnect-delay-ms <ms>
  --retry-after-ms <ms>
  --request-id <id>
  --tool-name <name>
  --tool-arguments <json>

Other:
  --help
";

/// Parsed CLI configuration, including a pre-listen unavailable interval.
#[derive(Clone)]
pub struct MockLlmCliConfig {
    /// Server options after removing the lifecycle-only `connection_refused` entry.
    pub server: MockLlmServerOptions,
    /// Delay before binding the model port; an integer from zero through the Node timer maximum.
    pub listen_delay_ms: u64,
    /// Whether the original sequence requested a true pre-listen refusal phase.
    pub starts_unavailable: bool,
}

/// Result of parsing `dsh-llm-mock-server` arguments.
#[derive(Clone)]
pub enum MockLlmCliParseResult {
    /// `--help` was present anywhere in the arguments.
    Help,
    /// A validated run configuration.
    Run(MockLlmCliConfig),
}

/// `Number(value)` semantics for the numeric inputs this parser accepts:
/// surrounding whitespace is ignored, empty means zero, hexadecimal `0x`
/// integers and the `Infinity` spellings follow JavaScript.
fn js_number(value: &str) -> Option<f64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    match trimmed {
        "Infinity" | "+Infinity" => return Some(f64::INFINITY),
        "-Infinity" => return Some(f64::NEG_INFINITY),
        _ => {}
    }
    let signless = trimmed
        .strip_prefix('+')
        .or_else(|| trimmed.strip_prefix('-'));
    if let Some(rest) = signless {
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            let parsed = u64::from_str_radix(hex, 16).ok()? as f64;
            return Some(if trimmed.starts_with('-') {
                -parsed
            } else {
                parsed
            });
        }
    } else if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return Some(u64::from_str_radix(hex, 16).ok()? as f64);
    }
    // JavaScript requires the whole string to be numeric, which matches
    // Rust's strict float parsing for decimal and exponent forms.
    trimmed.parse::<f64>().ok()
}

fn number_value(option: &str, value: &str) -> Result<f64, String> {
    match js_number(value) {
        Some(parsed) if parsed.is_finite() => Ok(parsed),
        _ => Err(format!(
            "dsh-llm-mock-server: {option} must be a finite number"
        )),
    }
}

fn bounded_integer_value(option: &str, value: &str, min: i64, max: i64) -> Result<i64, String> {
    let parsed = number_value(option, value)?;
    if parsed.fract() != 0.0 || parsed < min as f64 || parsed > max as f64 {
        return Err(format!(
            "dsh-llm-mock-server: {option} must be an integer between {min} and {max}"
        ));
    }
    Ok(parsed as i64)
}

struct ParsedSequence {
    starts_unavailable: bool,
    sequence: Vec<String>,
}

fn parse_sequence(raw: &str) -> Result<ParsedSequence, String> {
    let entries: Vec<String> = raw
        .split(',')
        .map(|entry| entry.trim().to_string())
        .collect();
    if entries.iter().any(|entry| entry.is_empty()) {
        return Err(
            "dsh-llm-mock-server: --sequence must contain non-empty comma-separated behaviors"
                .into(),
        );
    }
    let starts_unavailable = entries[0] == CONNECTION_REFUSED_BEHAVIOR;
    if entries[1..]
        .iter()
        .any(|e| e == CONNECTION_REFUSED_BEHAVIOR)
    {
        return Err(
            "dsh-llm-mock-server: connection_refused is allowed only as the first behavior".into(),
        );
    }
    let request_entries: Vec<String> = if starts_unavailable {
        entries[1..].to_vec()
    } else {
        entries
    };
    if request_entries.is_empty() {
        return Err(
            "dsh-llm-mock-server: connection_refused must be followed by a request behavior".into(),
        );
    }
    for entry in &request_entries {
        if !MOCK_LLM_BEHAVIORS.contains(&entry.as_str()) {
            return Err(format!(
                "dsh-llm-mock-server: unknown behavior {}",
                serde_json::to_string(entry).expect("string serializes")
            ));
        }
    }
    Ok(ParsedSequence {
        starts_unavailable,
        sequence: request_entries,
    })
}

fn parse_random_weights(raw: &str) -> Result<HashMap<String, f64>, String> {
    let mut weights = HashMap::new();
    for entry in raw.split(',') {
        let parts: Vec<&str> = entry.split('=').collect();
        if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(
                "dsh-llm-mock-server: --random-weights expects behavior=weight comma-separated entries"
                    .into(),
            );
        }
        let behavior = parts[0];
        if !MOCK_LLM_BEHAVIORS.contains(&behavior) || behavior == "random" {
            return Err(format!(
                "dsh-llm-mock-server: random weight requires a concrete behavior, got {}",
                serde_json::to_string(behavior).expect("string serializes")
            ));
        }
        if weights.contains_key(behavior) {
            return Err(format!(
                "dsh-llm-mock-server: duplicate random weight for {}",
                serde_json::to_string(behavior).expect("string serializes")
            ));
        }
        weights.insert(
            behavior.to_string(),
            number_value("--random-weights", parts[1])?,
        );
    }
    Ok(weights)
}

/// String-valued flags; every other documented flag is boolean.
const STRING_OPTIONS: &[&str] = &[
    "sequence",
    "host",
    "port",
    "api-key",
    "listen-delay-ms",
    "seed",
    "random-weights",
    "success-text",
    "partial-text",
    "reasoning-text",
    "chunk-size",
    "chunk-delay-ms",
    "disconnect-delay-ms",
    "retry-after-ms",
    "request-id",
    "tool-name",
    "tool-arguments",
];

const BOOLEAN_OPTIONS: &[&str] = &["repeat-last", "help"];

/// Tokenize with `node:util` `parseArgs` strict-mode semantics: long options
/// only, `=` or space-separated values, no dash-leading separate values, no
/// positionals. Error spellings match `parseArgs` exactly.
fn tokenize(argv: &[String]) -> Result<(HashMap<String, String>, HashMap<String, bool>), String> {
    let mut strings: HashMap<String, String> = HashMap::new();
    let mut booleans: HashMap<String, bool> = HashMap::new();
    let mut index = 0;
    let mut positional_only = false;
    while index < argv.len() {
        let token = &argv[index];
        index += 1;
        if positional_only {
            return Err(format!("Unexpected argument '{token}'"));
        }
        if token == "--" {
            positional_only = true;
            continue;
        }
        if let Some(long) = token.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            if BOOLEAN_OPTIONS.contains(&name) {
                if inline.is_some() {
                    return Err(format!("Option '--{name}' does not take an argument"));
                }
                booleans.insert(name.to_string(), true);
                continue;
            }
            if !STRING_OPTIONS.contains(&name) {
                return Err(format!("Unknown option '--{name}'"));
            }
            let value = match inline {
                Some(value) => value,
                None => {
                    let missing = || format!("Option '--{name} <value>' argument missing");
                    if index >= argv.len() {
                        return Err(missing());
                    }
                    let next = &argv[index];
                    if next.starts_with('-') && next.len() > 1 {
                        return Err(missing());
                    }
                    index += 1;
                    next.clone()
                }
            };
            strings.insert(name.to_string(), value);
            continue;
        }
        if token.starts_with('-') && token.len() > 1 {
            let short = token.chars().nth(1).unwrap_or('-');
            return Err(format!("Unknown option '-{short}'"));
        }
        return Err(format!("Unexpected argument '{token}'"));
    }
    Ok((strings, booleans))
}

/// Integer validation mirroring `resolveOptions`, applied where the Rust
/// option types cannot represent a non-integer JavaScript number.
fn server_integer(name: &str, value: f64, min: i64, max: i64) -> Result<i64, String> {
    if value.fract() != 0.0 || value < min as f64 || value > max as f64 {
        return Err(format!(
            "llm-mock-server: {name} must be an integer between {min} and {max}"
        ));
    }
    Ok(value as i64)
}

/**
 * Parse standalone server arguments without starting a process or listener.
 * Tokenizing rides the `parseArgs` emulation above (strict, no positionals);
 * numeric coercion, bounds, and cross-option constraints remain manual.
 */
pub fn parse_mock_llm_cli_args(argv: &[String]) -> Result<MockLlmCliParseResult, String> {
    if argv.iter().any(|arg| arg == "--help") {
        return Ok(MockLlmCliParseResult::Help);
    }

    let (values, booleans) = tokenize(argv)?;
    let get = |name: &str| values.get(name).cloned();

    let host = get("host");
    let port = match get("port") {
        None => 8_000.0,
        Some(value) => number_value("--port", &value)?,
    };
    let api_key = get("api-key");
    let listen_delay_ms = match get("listen-delay-ms") {
        None => None,
        Some(value) => Some(bounded_integer_value(
            "--listen-delay-ms",
            &value,
            0,
            MAX_MOCK_LLM_TIMER_DELAY_MS as i64,
        )? as u64),
    };
    let repeat_last = booleans.get("repeat-last").copied().unwrap_or(false);
    let random_seed = match get("seed") {
        None => None,
        Some(value) => Some(number_value("--seed", &value)?),
    };
    let random_weights = match get("random-weights") {
        None => None,
        Some(value) => Some(parse_random_weights(&value)?),
    };
    let success_text = get("success-text");
    let partial_text = get("partial-text");
    let reasoning_text = get("reasoning-text");
    let chunk_size = match get("chunk-size") {
        None => None,
        Some(value) => Some(number_value("--chunk-size", &value)?),
    };
    let chunk_delay_ms = match get("chunk-delay-ms") {
        None => None,
        Some(value) => Some(number_value("--chunk-delay-ms", &value)?),
    };
    let disconnect_delay_ms = match get("disconnect-delay-ms") {
        None => None,
        Some(value) => Some(number_value("--disconnect-delay-ms", &value)?),
    };
    let retry_after_ms = match get("retry-after-ms") {
        None => None,
        Some(value) => Some(number_value("--retry-after-ms", &value)?),
    };
    let request_id = get("request-id");
    let tool_name = get("tool-name");
    let tool_arguments = get("tool-arguments");

    let sequence_raw = match get("sequence") {
        None => return Err("dsh-llm-mock-server: --sequence is required".into()),
        Some(value) => value,
    };
    let parsed_sequence = parse_sequence(&sequence_raw)?;
    if parsed_sequence.starts_unavailable && port == 0.0 {
        return Err(
            "dsh-llm-mock-server: connection_refused requires an explicit nonzero --port".into(),
        );
    }
    if !parsed_sequence.starts_unavailable && listen_delay_ms.is_some() {
        return Err(
            "dsh-llm-mock-server: --listen-delay-ms requires connection_refused first in --sequence"
                .into(),
        );
    }
    if !parsed_sequence.sequence.iter().any(|b| b == "random")
        && (random_seed.is_some() || random_weights.is_some())
    {
        return Err(
            "dsh-llm-mock-server: --seed and --random-weights require random in --sequence".into(),
        );
    }

    let server = MockLlmServerOptions {
        sequence: parsed_sequence.sequence,
        port: Some(server_integer("port", port, 0, 65_535)? as u16),
        repeat_last: Some(repeat_last),
        random_seed: random_seed
            .map(|seed| server_integer("randomSeed", seed, 0, 0xffff_ffff).map(|v| v as u32))
            .transpose()?,
        random_weights,
        host,
        api_key,
        success_text,
        partial_text,
        reasoning_text,
        chunk_size: chunk_size
            .map(|size| server_integer("chunkSize", size, 1, i64::MAX).map(|v| v as usize))
            .transpose()?,
        chunk_delay_ms: chunk_delay_ms
            .map(|ms| {
                server_integer("chunkDelayMs", ms, 0, MAX_MOCK_LLM_TIMER_DELAY_MS as i64)
                    .map(|v| v as u64)
            })
            .transpose()?,
        disconnect_delay_ms: disconnect_delay_ms
            .map(|ms| {
                server_integer(
                    "disconnectDelayMs",
                    ms,
                    0,
                    MAX_MOCK_LLM_TIMER_DELAY_MS as i64,
                )
                .map(|v| v as u64)
            })
            .transpose()?,
        retry_after_ms: retry_after_ms
            .map(|ms| {
                server_integer("retryAfterMs", ms, 1, MAX_MOCK_LLM_TIMER_DELAY_MS as i64)
                    .map(|v| v as u64)
            })
            .transpose()?,
        request_id,
        tool_name,
        tool_arguments,
        ..Default::default()
    };

    Ok(MockLlmCliParseResult::Run(MockLlmCliConfig {
        server,
        listen_delay_ms: if parsed_sequence.starts_unavailable {
            listen_delay_ms.unwrap_or(DEFAULT_LISTEN_DELAY_MS)
        } else {
            0
        },
        starts_unavailable: parsed_sequence.starts_unavailable,
    }))
}

/// JSONL wire shape of one telemetry event, camelCase like the TypeScript CLI.
pub fn mock_llm_server_event_json(event: &MockLlmServerEvent) -> serde_json::Value {
    match event {
        MockLlmServerEvent::Request {
            attempt,
            script_behavior,
            behavior,
            path,
        } => json!({
            "type": "request",
            "attempt": attempt,
            "scriptBehavior": script_behavior,
            "behavior": behavior,
            "path": path,
        }),
        MockLlmServerEvent::Result {
            attempt,
            script_behavior,
            behavior,
            outcome,
            chunks_sent,
        } => json!({
            "type": "result",
            "attempt": attempt,
            "scriptBehavior": script_behavior,
            "behavior": behavior,
            "outcome": outcome.as_str(),
            "chunksSent": chunks_sent,
        }),
    }
}

/**
 * Standalone process wrapper mirroring `src/bin.ts`: parse arguments, write
 * the optional `unavailable` line, run the server with JSONL telemetry on
 * stdout, write the `ready` line, and close on SIGINT (130) or SIGTERM (143).
 * `stdout`/`stderr` receive one line per call, without the trailing newline.
 * Returns the process exit code.
 */
pub async fn run_mock_llm_server_bin(
    argv: &[String],
    stdout: impl Fn(&str) + Send + Sync + 'static,
    stderr: impl Fn(&str),
) -> i32 {
    let parsed = match parse_mock_llm_cli_args(argv) {
        Ok(parsed) => parsed,
        Err(error) => {
            stderr(&format!("{error}\n\n{}", MOCK_LLM_CLI_USAGE.trim_end()));
            return 1;
        }
    };
    let config = match parsed {
        MockLlmCliParseResult::Help => {
            stdout(MOCK_LLM_CLI_USAGE.trim_end());
            return 0;
        }
        MockLlmCliParseResult::Run(config) => config,
    };

    let host = config
        .server
        .host
        .clone()
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let port = config.server.port.unwrap_or(8_000);
    if config.starts_unavailable {
        stdout(
            &json!({
                "type": "unavailable",
                "baseURL": format!("http://{host}:{port}/v1"),
                "listenDelayMs": config.listen_delay_ms,
            })
            .to_string(),
        );
        sleep(Duration::from_millis(config.listen_delay_ms)).await;
    }

    let stdout = Arc::new(stdout);
    let observer = {
        let stdout = Arc::clone(&stdout);
        move |event: &MockLlmServerEvent| {
            stdout(&mock_llm_server_event_json(event).to_string());
        }
    };
    let mut options = config.server;
    options.on_event = Some(Arc::new(observer));
    let server = match start_mock_llm_server(options).await {
        Ok(server) => server,
        Err(error) => {
            stderr(&format!("{error}\n\n{}", MOCK_LLM_CLI_USAGE.trim_end()));
            return 1;
        }
    };
    stdout(
        &json!({
            "type": "ready",
            "baseURL": format!("{}/v1", server.base_url),
            "randomSeed": server.random_seed,
        })
        .to_string(),
    );

    let code = wait_for_close_signal().await;
    server.close().await;
    code
}

#[cfg(unix)]
async fn wait_for_close_signal() -> i32 {
    use dsh_prelude::tokio::signal::unix::{SignalKind, signal};

    let mut terminate = match signal(SignalKind::terminate()) {
        Ok(listener) => listener,
        Err(_) => {
            dsh_prelude::tokio::signal::ctrl_c().await.ok();
            return 130;
        }
    };
    dsh_prelude::tokio::select! {
        result = dsh_prelude::tokio::signal::ctrl_c() => {
            let _ = result;
            130
        }
        _ = terminate.recv() => 143,
    }
}

#[cfg(not(unix))]
async fn wait_for_close_signal() -> i32 {
    let _ = dsh_prelude::tokio::signal::ctrl_c().await;
    130
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(argv: &[&str]) -> Vec<String> {
        argv.iter().map(|a| a.to_string()).collect()
    }

    fn parse(argv: &[&str]) -> Result<MockLlmCliParseResult, String> {
        parse_mock_llm_cli_args(&args(argv))
    }

    #[test]
    fn help_does_not_require_a_sequence() {
        assert!(matches!(
            parse(&["--help"]),
            Ok(MockLlmCliParseResult::Help)
        ));
        assert!(MOCK_LLM_CLI_USAGE.contains("--sequence"));
    }

    #[test]
    fn parses_every_request_and_listener_option() {
        let result = parse(&[
            "--sequence",
            "connection_refused,partial_disconnect,success",
            "--host",
            "localhost",
            "--port",
            "9010",
            "--api-key",
            "mock-key",
            "--listen-delay-ms",
            "100",
            "--repeat-last",
            "--success-text",
            "done",
            "--partial-text",
            "half",
            "--reasoning-text",
            "think",
            "--chunk-size",
            "2",
            "--chunk-delay-ms",
            "3",
            "--disconnect-delay-ms",
            "4",
            "--retry-after-ms",
            "5000",
            "--request-id",
            "request-1",
            "--tool-name",
            "lookup",
            "--tool-arguments",
            "{\"id\":1}",
        ])
        .expect("valid argv parses");
        let MockLlmCliParseResult::Run(config) = result else {
            panic!("expected run configuration");
        };
        assert!(config.starts_unavailable);
        assert_eq!(config.listen_delay_ms, 100);
        let server = &config.server;
        assert_eq!(server.sequence, vec!["partial_disconnect", "success"]);
        assert_eq!(server.host.as_deref(), Some("localhost"));
        assert_eq!(server.port, Some(9010));
        assert_eq!(server.api_key.as_deref(), Some("mock-key"));
        assert_eq!(server.repeat_last, Some(true));
        assert_eq!(server.success_text.as_deref(), Some("done"));
        assert_eq!(server.partial_text.as_deref(), Some("half"));
        assert_eq!(server.reasoning_text.as_deref(), Some("think"));
        assert_eq!(server.chunk_size, Some(2));
        assert_eq!(server.chunk_delay_ms, Some(3));
        assert_eq!(server.disconnect_delay_ms, Some(4));
        assert_eq!(server.retry_after_ms, Some(5000));
        assert_eq!(server.request_id.as_deref(), Some("request-1"));
        assert_eq!(server.tool_name.as_deref(), Some("lookup"));
        assert_eq!(server.tool_arguments.as_deref(), Some("{\"id\":1}"));
    }

    #[test]
    fn uses_standalone_defaults_for_an_ordinary_sequence() {
        let Ok(MockLlmCliParseResult::Run(config)) = parse(&["--sequence", "success"]) else {
            panic!("expected run configuration");
        };
        assert!(!config.starts_unavailable);
        assert_eq!(config.listen_delay_ms, 0);
        assert_eq!(config.server.sequence, vec!["success"]);
        assert_eq!(config.server.port, Some(8000));
        assert_eq!(config.server.repeat_last, Some(false));
    }

    #[test]
    fn uses_the_default_unavailable_interval() {
        let Ok(MockLlmCliParseResult::Run(config)) =
            parse(&["--sequence", "connection_refused,success", "--port", "8001"])
        else {
            panic!("expected run configuration");
        };
        assert!(config.starts_unavailable);
        assert_eq!(config.listen_delay_ms, 750);
    }

    #[test]
    fn parses_a_reproducible_weighted_random_profile() {
        let Ok(MockLlmCliParseResult::Run(config)) = parse(&[
            "--sequence",
            "random",
            "--repeat-last",
            "--seed",
            "42",
            "--random-weights",
            "success=8,partial_disconnect=2",
        ]) else {
            panic!("expected run configuration");
        };
        assert_eq!(config.server.random_seed, Some(42));
        let weights = config.server.random_weights.as_ref().expect("weights");
        assert_eq!(weights.get("success"), Some(&8.0));
        assert_eq!(weights.get("partial_disconnect"), Some(&2.0));
    }

    #[test]
    fn rejects_invalid_argv() {
        let cases: Vec<(Vec<&str>, &str)> = vec![
            (vec![], "--sequence is required"),
            (vec!["--wat"], "Unknown option '--wat'"),
            (vec!["--wat", "x"], "Unknown option '--wat'"),
            (vec!["--port"], "Option '--port <value>' argument missing"),
            (
                vec!["--sequence", "success", "stray"],
                "Unexpected argument 'stray'",
            ),
            (
                vec!["--port", "NaN", "--sequence", "success"],
                "finite number",
            ),
            (vec!["--sequence", "success,"], "non-empty"),
            (
                vec!["--sequence", "success,connection_refused"],
                "only as the first",
            ),
            (vec!["--sequence", "connection_refused"], "must be followed"),
            (vec!["--sequence", "unknown"], "unknown behavior"),
            (
                vec!["--sequence", "connection_refused,success", "--port", "0"],
                "nonzero",
            ),
            (
                vec!["--sequence", "success", "--listen-delay-ms", "5"],
                "requires connection_refused",
            ),
            (
                vec![
                    "--sequence",
                    "connection_refused,success",
                    "--listen-delay-ms=-1",
                ],
                "integer between 0 and 2147483647",
            ),
            (
                vec![
                    "--sequence",
                    "connection_refused,success",
                    "--listen-delay-ms",
                    "1.5",
                ],
                "integer between 0 and 2147483647",
            ),
            (
                vec![
                    "--sequence",
                    "connection_refused,success",
                    "--listen-delay-ms",
                    "2147483648",
                ],
                "integer between 0 and 2147483647",
            ),
            (
                vec!["--sequence", "success", "--seed", "1"],
                "require random",
            ),
            (
                vec!["--sequence", "random", "--random-weights", "success"],
                "expects behavior=weight",
            ),
            (
                vec!["--sequence", "random", "--random-weights", "random=1"],
                "concrete behavior",
            ),
            (
                vec![
                    "--sequence",
                    "random",
                    "--random-weights",
                    "success=1,success=2",
                ],
                "duplicate",
            ),
            (
                vec!["--sequence", "random", "--random-weights", "success=nope"],
                "finite number",
            ),
        ];
        for (argv, expected) in cases {
            let error = parse(&argv)
                .err()
                .unwrap_or_else(|| panic!("{argv:?} should fail"));
            assert!(
                error.contains(expected),
                "argv {argv:?}: error {error:?} should contain {expected:?}"
            );
        }
    }

    #[test]
    fn equals_syntax_parses_values() {
        let Ok(MockLlmCliParseResult::Run(config)) = parse(&["--sequence=success", "--port=9010"])
        else {
            panic!("expected run configuration");
        };
        assert_eq!(config.server.port, Some(9010));
    }
}
