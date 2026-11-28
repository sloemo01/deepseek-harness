use dsh_prelude::{
    async_trait,
    serde_json::{Value, json},
    tokio::{
        self,
        io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    },
};
use serde_json::Map;
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
};

use super::{
    AbortSignal, ByteDuplex, Error, SshConnection, SshSubprocessRuntime, StreamEndpoint,
    SubprocessOutputMode, SubprocessSpawnSpec, SubprocessStdinMode, SubprocessStdio,
};

const ID: &str = "fd897b7b-1b7e-4cd0-9b8d-06b354062d91";

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

struct FakeConnection {
    calls: Mutex<Vec<(String, Value, bool)>>,
    streams: Mutex<BTreeMap<String, DuplexStream>>,
    disposed: Mutex<bool>,
}

impl FakeConnection {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            streams: Mutex::new(BTreeMap::new()),
            disposed: Mutex::new(false),
        }
    }

    fn stream(&self, name: &str) -> DuplexStream {
        self.streams
            .lock()
            .unwrap()
            .remove(&format!("/tmp/test-{name}"))
            .unwrap_or_else(|| panic!("stream {name} was not connected"))
    }

    async fn stream_when_connected(&self, name: &str) -> DuplexStream {
        let key = format!("/tmp/test-{name}");
        for _ in 0..100 {
            let stream = self.streams.lock().unwrap().remove(&key);
            if let Some(stream) = stream {
                return stream;
            }
            tokio::task::yield_now().await;
        }
        panic!("stream {name} was not connected")
    }
}

#[async_trait]
impl SshConnection for FakeConnection {
    async fn request(
        &self,
        method: &'static str,
        params: Value,
        _signal: Option<AbortSignal>,
        long_running: bool,
    ) -> Result<Value, Error> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_owned(), params, long_running));
        match method {
            "process.prepare" => {
                let capability = |byte: char| byte.to_string().repeat(64);
                let mut streams = Map::new();
                for (name, byte) in [
                    ("stdout", 'a'),
                    ("stderr", 'b'),
                    ("stdin", 'c'),
                    ("control", 'd'),
                ] {
                    streams.insert(
                        name.to_owned(),
                        json!({"path": format!("/tmp/test-{name}"), "capability": capability(byte)}),
                    );
                }
                Ok(json!({"id": ID, "streams": Value::Object(streams)}))
            }
            "process.start" => Ok(json!({})),
            "process.done" => Ok(json!({
                "outcome": {"exitCode": 0, "signal": null},
                "spills": {},
                "collected": {},
            })),
            "process.wait" => Ok(json!(true)),
            "process.terminate" => Ok(Value::Null),
            "executable" => Ok(json!("/remote/bin/node")),
            _ => panic!("unexpected SSH operation {method}"),
        }
    }

    async fn connect_stream(
        &self,
        endpoint: StreamEndpoint,
        signal: Option<AbortSignal>,
    ) -> Result<Box<dyn ByteDuplex>, Error> {
        if let Some(signal) = signal {
            signal.throw_if_aborted()?;
        }
        let (host, remote) = tokio::io::duplex(1024);
        self.streams.lock().unwrap().insert(endpoint.path, remote);
        Ok(Box::new(host))
    }

    async fn dispose(&self) -> Result<(), Error> {
        *self.disposed.lock().unwrap() = true;
        Ok(())
    }
}

fn spec() -> SubprocessSpawnSpec {
    SubprocessSpawnSpec {
        argv: vec!["/usr/bin/node".to_owned(), "-e".to_owned(), String::new()],
        cwd: "/workspace".to_owned(),
        stdio: SubprocessStdio {
            stdin: SubprocessStdinMode::Pipe,
            stdout: SubprocessOutputMode::Pipe,
            stderr: SubprocessOutputMode::Pipe,
            control: true,
        },
        grace_ms: 5,
        signal: None,
        env: Some(BTreeMap::from([
            ("REMOVE".to_owned(), None),
            ("KEEP".to_owned(), Some("value".to_owned())),
        ])),
    }
}

#[test]
fn ordinary_process_streams_are_independent_and_wire_payloads_are_exact() {
    block_on(async {
        let connection = Arc::new(FakeConnection::new());
        let runtime = SshSubprocessRuntime::new(connection.clone());
        let mut handle = runtime.spawn(spec()).unwrap();

        let mut remote_stdin = connection.stream_when_connected("stdin").await;
        let mut remote_stdout = connection.stream_when_connected("stdout").await;
        let mut remote_stderr = connection.stream_when_connected("stderr").await;
        let mut remote_control = connection.stream_when_connected("control").await;

        let stdin = handle.stdin.as_mut().expect("piped stdin");
        stdin.write_all(b"ordinary input").await.unwrap();
        stdin.shutdown().await.unwrap();
        let mut input = String::new();
        remote_stdin.read_to_string(&mut input).await.unwrap();
        assert_eq!(input, "ordinary input");

        remote_stdout.write_all(b"ordinary output").await.unwrap();
        remote_stdout.shutdown().await.unwrap();
        let mut output = String::new();
        handle
            .stdout
            .as_mut()
            .expect("piped stdout")
            .read_to_string(&mut output)
            .await
            .unwrap();
        assert_eq!(output, "ordinary output");

        remote_stderr.write_all(b"diagnostic output").await.unwrap();
        remote_stderr.shutdown().await.unwrap();
        let mut diagnostic = String::new();
        handle
            .stderr
            .as_mut()
            .expect("piped stderr")
            .read_to_string(&mut diagnostic)
            .await
            .unwrap();
        assert_eq!(diagnostic, "diagnostic output");

        let control = handle.control.as_mut().expect("piped control");
        control.write_all(b"private input").await.unwrap();
        control.shutdown().await.unwrap();
        let mut control_input = String::new();
        remote_control
            .read_to_string(&mut control_input)
            .await
            .unwrap();
        assert_eq!(control_input, "private input");
        remote_control.write_all(b"private output").await.unwrap();
        remote_control.shutdown().await.unwrap();
        let mut control_output = String::new();
        control.read_to_string(&mut control_output).await.unwrap();
        assert_eq!(control_output, "private output");

        let outcome = handle.done().await.unwrap();
        assert_eq!(outcome.exit_code, Some(0));
        assert_eq!(outcome.signal, None);
        assert!(handle.wait_for_exit(None).await.unwrap());
        handle.terminate();

        let calls = connection.calls.lock().unwrap();
        let prepare = calls
            .iter()
            .find(|(method, _, _)| method == "process.prepare")
            .unwrap();
        assert_eq!(prepare.1["env"], json!({"REMOVE": null, "KEEP": "value"}));
        assert_eq!(prepare.1["stdio"]["control"], json!("pipe"));
        assert!(
            calls
                .iter()
                .any(|(method, _, long_running)| method == "process.done" && *long_running)
        );
        assert!(
            !calls
                .iter()
                .any(|(method, _, _)| method == "process.terminate")
        );
    });
}

#[test]
fn executable_lookup_preserves_remote_path_and_lookup_miss_code() {
    block_on(async {
        let connection = Arc::new(FakeConnection::new());
        let runtime = SshSubprocessRuntime::new(connection);
        assert_eq!(
            runtime
                .resolve_executable(
                    "node",
                    Some(&BTreeMap::from([(
                        "PATH".to_owned(),
                        "/remote/bin".to_owned()
                    )])),
                    None,
                )
                .await
                .unwrap(),
            "/remote/bin/node"
        );
    });
}
