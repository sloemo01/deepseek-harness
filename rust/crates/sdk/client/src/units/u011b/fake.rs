//! Fake-runtime integration coverage: a scripted python3 stand-in speaks the
//! newline-delimited JSON-RPC protocol on stdio, driven entirely by env vars
//! (mirroring the oracle's `fake-runtime.ts` vocabulary subset). Tests skip
//! when no python3 interpreter is available.

#![cfg(test)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use dsh_prelude::serde_json::{Map, Value, json};

use super::api::DeepSeekHarness;
use super::client::{HarnessClient, QueryInput};
use super::launch::RuntimeProcessOptions;
use super::types::{DeepSeekHarnessOptions, HarnessClientOptions};

const FAKE_RUNTIME: &str = r#"
import json, os, signal, sys

env = os.environ

if env.get('FAKE_STDERR'):
    sys.stderr.write(env['FAKE_STDERR'] + '\n')
    sys.stderr.flush()
if env.get('FAKE_EXIT_BEFORE_INIT'):
    sys.exit(3)

ignore_eof = bool(env.get('FAKE_IGNORE_EOF'))
eof_seen = []

def on_sigterm(signum, frame):
    if env.get('FAKE_SIGTERM_FILE'):
        with open(env['FAKE_SIGTERM_FILE'], 'w') as handle:
            handle.write('sigterm\n')
    if not env.get('FAKE_TRAP_SIGTERM'):
        sys.exit(0)

signal.signal(signal.SIGTERM, on_sigterm)

def write(message):
    sys.stdout.write(json.dumps(message) + '\n')
    sys.stdout.flush()

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    try:
        frame = json.loads(line)
    except ValueError:
        continue
    method = frame.get('method')
    fid = frame.get('id')
    if method == 'initialize':
        if env.get('FAKE_HANG_INIT'):
            continue
        write({'jsonrpc': '2.0', 'id': fid, 'result': {'serverInfo': {'name': 'deepseek-harness-sdk-runtime', 'version': '1.0.0'}}})
    elif method == 'session/prompt' or method == 'session/query':
        if env.get('FAKE_HANG_PROMPT'):
            continue
        params = frame.get('params', {})
        session = params.get('sessionId', '')
        text = env.get('FAKE_TEXT', 'hello from fake runtime')
        write({'jsonrpc': '2.0', 'method': 'session.event', 'params': {'sessionId': session, 'event': {
            'type': 'agent/inbox/spliced', 'data': {'inserted': [{'id': 'message-1'}]}}}})
        write({'jsonrpc': '2.0', 'method': 'session.event', 'params': {'sessionId': session, 'event': {
            'type': 'assistant/message', 'data': {'message': {'content': [{'type': 'text', 'text': text}]}}}}})
        write({'jsonrpc': '2.0', 'method': 'session.event', 'params': {'sessionId': session, 'event': {
            'type': 'turn/end', 'data': {'reason': {'kind': 'completed'}}}}})
        if method == 'session/prompt':
            write({'jsonrpc': '2.0', 'id': fid, 'result': {'messageId': 'message-1'}})
        else:
            write({'jsonrpc': '2.0', 'id': fid, 'result': {'kind': 'prompt', 'messageId': 'message-1'}})
        write({'jsonrpc': '2.0', 'method': 'session.status', 'params': {'sessionId': session, 'status': 'idle'}})
    elif method == 'shutdown':
        write({'jsonrpc': '2.0', 'id': fid, 'result': {}})
        if not ignore_eof:
            sys.exit(0)
    # unknown requests: -32601-equivalent silence is fine for these probes

if ignore_eof:
    import time
    while True:
        time.sleep(1)
"#;

fn python3() -> Option<PathBuf> {
    for candidate in [
        "/usr/bin/python3",
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
    ] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            return Some(path);
        }
    }
    // Fall back to PATH resolution.
    which::which("python3").ok()
}

mod which {
    use std::path::PathBuf;
    pub fn which(program: &str) -> std::io::Result<PathBuf> {
        let output = std::process::Command::new("/usr/bin/which")
            .arg(program)
            .output()?;
        if !output.status.success() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                program.to_owned(),
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok(PathBuf::from(text))
    }
}

fn write_fake_runtime() -> Option<PathBuf> {
    python3()?;
    let dir = std::env::temp_dir().join(format!("dsh-fake-runtime-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let script = dir.join("fake_runtime.py");
    std::fs::write(&script, FAKE_RUNTIME).ok()?;
    Some(script)
}

fn fake_launch(
    script: &PathBuf,
    env: &[(&str, &str)],
    configure: impl FnOnce(&mut HarnessClientOptions),
) -> Arc<RuntimeProcessOptions> {
    let python = python3().expect("python3 resolution");
    let mut environment: HashMap<String, String> = std::env::vars().collect();
    for (key, value) in env {
        environment.insert((*key).to_owned(), (*value).to_owned());
    }
    let mut options = HarnessClientOptions::default();
    configure(&mut options);
    let configure_environment = environment.clone();
    Arc::new(RuntimeProcessOptions {
        command: python,
        args: vec![script.to_string_lossy().into_owned()],
        cwd: None,
        environment: Arc::new(move || configure_environment.clone()),
        description: "dsh profile \"sdk\"".to_owned(),
        initialize_timeout_ms: options.initialize_timeout_ms.unwrap_or(10_000),
        request_timeout_ms: options.request_timeout_ms,
        shutdown_timeout_ms: options.shutdown_timeout_ms,
        dispose_eof_grace_ms: options.dispose_eof_grace_ms,
        dispose_grace_ms: options.dispose_grace_ms,
    })
}

fn initialize_params() -> Map<String, Value> {
    let mut params = Map::new();
    params.insert("cwd".into(), Value::String("/tmp".into()));
    params.insert("provider".into(), Value::String("p".into()));
    params.insert("model".into(), Value::String("m".into()));
    params
}

#[tokio::test]
async fn handshake_prompt_notifications_and_clean_close() {
    let Some(script) = write_fake_runtime() else {
        eprintln!("skipping: python3 unavailable");
        return;
    };
    let client = HarnessClient::create_process_client(fake_launch(&script, &[], |_| {}));
    let identity = client
        .initialize(initialize_params())
        .await
        .expect("initialize");
    assert_eq!(
        identity
            .get("serverInfo")
            .and_then(|info| info.get("name"))
            .and_then(Value::as_str),
        Some("deepseek-harness-sdk-runtime")
    );

    let all = client.subscribe(None);
    let message_id = client
        .prompt(
            "sub-test",
            vec![json!({"type": "text", "text": "go"})],
            None,
        )
        .await
        .expect("prompt");
    assert_eq!(message_id, "message-1");
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), all.next())
        .await
        .expect("notification wait")
        .expect("notification");
    assert_eq!(first.method, "session.event");
    client.close().await.expect("close");
    // Runtime teardown stops future delivery but keeps what was already
    // delivered drainable; the terminal failure surfaces after the drain.
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(5), all.next()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                assert!(
                    matches!(error, super::types::SdkClientError::TransportClosed(_)),
                    "expected transport closure, got {error}"
                );
                break;
            }
            Err(_) => panic!("subscription parked after runtime close"),
        }
    }
}

#[tokio::test]
async fn dead_runtime_carries_exit_code_in_request_errors() {
    let Some(script) = write_fake_runtime() else {
        eprintln!("skipping: python3 unavailable");
        return;
    };
    let client = HarnessClient::create_process_client(fake_launch(
        &script,
        &[("FAKE_EXIT_BEFORE_INIT", "1")],
        |_| {},
    ));
    let error = client.initialize(initialize_params()).await.unwrap_err();
    assert!(
        error.message().contains("exit code: 3"),
        "expected exit code diagnostic, got: {}",
        error.message()
    );
}

#[tokio::test]
async fn request_timeout_abandons_with_exact_text() {
    let Some(script) = write_fake_runtime() else {
        eprintln!("skipping: python3 unavailable");
        return;
    };
    let client = HarnessClient::create_process_client(fake_launch(
        &script,
        &[("FAKE_HANG_INIT", "1")],
        |options| {
            options.initialize_timeout_ms = Some(50);
        },
    ));
    let error = client.initialize(initialize_params()).await.unwrap_err();
    assert!(
        error
            .message()
            .starts_with("initialize timed out after 50ms waiting for dsh profile \"sdk\""),
        "unexpected timeout text: {}",
        error.message()
    );
    let _ = client.close().await;
}

#[tokio::test]
async fn stderr_tail_appears_in_timeout_diagnostics() {
    let Some(script) = write_fake_runtime() else {
        eprintln!("skipping: python3 unavailable");
        return;
    };
    let client = HarnessClient::create_process_client(fake_launch(
        &script,
        &[
            ("FAKE_HANG_INIT", "1"),
            (
                "FAKE_STDERR",
                "runtime accepted initialize but hung the prompt",
            ),
        ],
        |options| {
            options.initialize_timeout_ms = Some(2_000);
        },
    ));
    let error = client.initialize(initialize_params()).await.unwrap_err();
    assert!(
        error
            .message()
            .contains("; stderr tail:\nruntime accepted initialize but hung the prompt"),
        "unexpected timeout text: {}",
        error.message()
    );
    let _ = client.close().await;
}

#[tokio::test]
async fn dispose_ladder_escalates_to_sigterm() {
    let Some(script) = write_fake_runtime() else {
        eprintln!("skipping: python3 unavailable");
        return;
    };
    let sigterm_file =
        std::env::temp_dir().join(format!("dsh-sigterm-probe-{}", std::process::id()));
    let _ = std::fs::remove_file(&sigterm_file);
    let client = HarnessClient::create_process_client(fake_launch(
        &script,
        &[
            ("FAKE_IGNORE_EOF", "1"),
            ("FAKE_SIGTERM_FILE", sigterm_file.to_str().expect("utf8")),
        ],
        |options| {
            options.shutdown_timeout_ms = Some(100);
            options.dispose_eof_grace_ms = Some(200);
            options.dispose_grace_ms = Some(3_000);
        },
    ));
    client
        .initialize(initialize_params())
        .await
        .expect("initialize");
    client.close().await.expect("close escalates and resolves");
    assert!(sigterm_file.exists(), "SIGTERM rung should have fired");
    let _ = std::fs::remove_file(&sigterm_file);
}

#[tokio::test]
async fn high_level_run_collects_final_response() {
    let Some(script) = write_fake_runtime() else {
        eprintln!("skipping: python3 unavailable");
        return;
    };
    let runtime = fake_launch(&script, &[("FAKE_TEXT", "high-level hello")], |_| {});
    let harness =
        DeepSeekHarness::create_process_harness(runtime, DeepSeekHarnessOptions::default());
    let result = harness
        .run(&QueryInput::Text("go"), super::api::RunOptions::default())
        .await
        .expect("run");
    assert_eq!(result.final_response, "high-level hello");
    assert_eq!(result.finish_reason.as_deref(), Some("completed"));
    assert!(result.session_id.starts_with("session-"));
    assert!(!result.notifications.is_empty());
    harness.close().await.expect("close");
}
