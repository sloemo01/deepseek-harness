use super::*;
use dsh_lsp_lsp::units::u111a::{
    CancellationToken, LspError, Operation, Position, Provider, ProviderId, Query, QueryResult,
};
use dsh_prelude::async_trait;
use dsh_subprocess_subprocess::units::u111c::{
    InteractiveChild, InteractiveProvider, ManagedProcess, ProcessOutcome, SpawnSpec,
};
use serde_json::{Value, json};
use std::{
    future::Future,
    io,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct FixtureHost;
#[async_trait]
impl Host for FixtureHost {
    async fn workspace(&self, _: &str, _: &CancellationToken) -> Result<Workspace, LspError> {
        Ok(Workspace {
            path: "/work".into(),
            uri: "file:///work".into(),
        })
    }

    async fn document(
        &self,
        _: &Workspace,
        _: &str,
        _: usize,
        _: &CancellationToken,
    ) -> Result<Document, LspError> {
        Ok(Document {
            uri: "file:///work/main.rs".into(),
            text: "fn main() {}".into(),
        })
    }
}

struct Lifecycle {
    stop: CancellationToken,
    done: CancellationToken,
}

impl ManagedProcess for Lifecycle {
    fn terminate(&self) {
        self.stop.cancel();
    }
    fn wait(&self) -> Pin<Box<dyn Future<Output = io::Result<ProcessOutcome>> + Send + '_>> {
        Box::pin(async {
            self.done.cancelled().await;
            Ok(ProcessOutcome::default())
        })
    }
}

#[derive(Default)]
struct FixtureProcess {
    starts: AtomicUsize,
    methods: Arc<Mutex<Vec<String>>>,
    ignored_cancel: CancellationToken,
}

impl InteractiveProvider for FixtureProcess {
    fn spawn_interactive(&self, spec: SpawnSpec) -> io::Result<InteractiveChild> {
        assert_eq!(spec.cwd.to_string_lossy(), "/work");
        self.starts.fetch_add(1, Ordering::Relaxed);
        let (server, client) = tokio::io::duplex(4096);
        let (stdout, stdin) = tokio::io::split(client);
        let lifecycle = Arc::new(Lifecycle {
            stop: CancellationToken::new(),
            done: CancellationToken::new(),
        });
        let managed = lifecycle.clone();
        let methods = self.methods.clone();
        let cancel_query = self.ignored_cancel.clone();
        tokio::spawn(async move {
            let mut server = server;
            let fixture = async {
                let mut decoder = FrameDecoder::new(8192);
                let mut buffer = [0; 2048];
                loop {
                    let count = server.read(&mut buffer).await.unwrap();
                    if count == 0 {
                        break;
                    }
                    for message in decoder.push(&buffer[..count]).unwrap() {
                        let method = message["method"].as_str().unwrap_or("");
                        methods.lock().unwrap().push(method.to_owned());
                        let result = match method {
                            "initialize" => {
                                assert_eq!(message["params"]["rootUri"], "file:///work");
                                json!({"capabilities":{"positionEncoding":"utf-16","hoverProvider":true,
                                    "referencesProvider":true,"textDocumentSync":{"openClose":true}}})
                            }
                            "textDocument/didOpen" => {
                                assert_eq!(
                                    message["params"]["textDocument"]["text"],
                                    "fn main() {}"
                                );
                                continue;
                            }
                            "textDocument/references" => {
                                assert_eq!(
                                    message["params"]["context"]["includeDeclaration"],
                                    true
                                );
                                json!([])
                            }
                            "textDocument/hover" => {
                                if message["params"]["position"]["line"] == 7 {
                                    cancel_query.cancel();
                                    continue;
                                }
                                json!({"contents":"doc"})
                            }
                            "shutdown" => Value::Null,
                            "exit" => return,
                            _ => continue,
                        };
                        server
                            .write_all(&encode_message(
                                &json!({"jsonrpc":"2.0","id":message["id"],"result":result}),
                            ))
                            .await
                            .unwrap();
                    }
                }
            };
            tokio::select! {
                () = managed.stop.cancelled() => {},
                () = fixture => {},
            }
            managed.done.cancel();
        });
        Ok(InteractiveChild {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr: Box::new(tokio::io::empty()),
            process: lifecycle,
        })
    }
}

fn query(operation: Operation, line: u64) -> Query {
    Query {
        operation,
        file_path: "main.rs".into(),
        position: Position { line, character: 0 },
        workspace_root: "/work".into(),
    }
}

#[tokio::test]
async fn reuses_stdio_and_restarts_after_unacknowledged_cancel() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let fixture = Arc::new(FixtureProcess::default());
        let provider = StdioProvider::new(
            StdioOptions {
                id: ProviderId("fixture".into()),
                extensions: [(".rs".into(), "rust".into())].into(),
                command: "fixture".into(),
                args: vec![],
                env: Default::default(),
                configuration: Value::Null,
                initialization_options: Value::Null,
                startup_timeout: Duration::from_secs(1),
                request_timeout: Duration::from_secs(1),
                shutdown_timeout: Duration::from_secs(1),
                cancel_grace: Duration::from_millis(30),
                max_message_bytes: 8192,
                max_document_bytes: 100,
            },
            Arc::new(FixtureHost),
            fixture.clone(),
        );
        let token = CancellationToken::new();
        let result = provider
            .query(query(Operation::FindReferences, 0), "rust", &token)
            .await
            .unwrap();
        assert_eq!(
            result,
            QueryResult::Locations {
                locations: vec![],
                resolved_workspace_uri: "file:///work".into()
            }
        );
        let result = provider
            .query(query(Operation::Hover, 0), "rust", &token)
            .await
            .unwrap();
        assert!(
            matches!(result, QueryResult::Hover { hover: Some(hover) } if hover.contents == "doc")
        );
        assert_eq!(fixture.starts.load(Ordering::Relaxed), 1);
        let cancelled = CancellationToken::new();
        let (_, result) = tokio::join!(
            async {
                fixture.ignored_cancel.cancelled().await;
                cancelled.cancel();
            },
            provider.query(query(Operation::Hover, 7), "rust", &cancelled)
        );
        assert_eq!(result.unwrap_err().code, "ABORTED");
        assert!(
            fixture
                .methods
                .lock()
                .unwrap()
                .contains(&"$/cancelRequest".to_owned())
        );
        provider
            .query(query(Operation::Hover, 0), "rust", &token)
            .await
            .unwrap();
        assert_eq!(fixture.starts.load(Ordering::Relaxed), 2);
        provider.dispose().await.unwrap();
        assert!(fixture.methods.lock().unwrap().ends_with(&[
            "textDocument/didClose".into(),
            "shutdown".into(),
            "exit".into()
        ]));
        assert_eq!(
            provider
                .query(query(Operation::Hover, 0), "rust", &token)
                .await
                .unwrap_err()
                .code,
            "LSP_DISPOSED"
        );
    })
    .await
    .unwrap();
}
