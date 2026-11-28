use super::{
    connection::{Connection, aborted},
    translate,
};
use dsh_lsp_lsp::units::u111a::{
    CancellationToken, LspError, Operation, Provider, ProviderId, Query, QueryResult,
};
use dsh_prelude::async_trait;
use dsh_subprocess_subprocess::units::u111c::{InteractiveProvider, SpawnSpec};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;

pub struct Workspace {
    pub path: PathBuf,
    pub uri: String,
}

pub struct Document {
    pub uri: String,
    pub text: String,
}

#[async_trait]
pub trait Host: Send + Sync {
    async fn workspace(&self, root: &str, token: &CancellationToken)
    -> Result<Workspace, LspError>;
    async fn document(
        &self,
        workspace: &Workspace,
        path: &str,
        max_bytes: usize,
        token: &CancellationToken,
    ) -> Result<Document, LspError>;
}

pub struct StdioOptions {
    pub id: ProviderId,
    pub extensions: BTreeMap<String, String>,
    pub command: OsString,
    pub args: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
    pub initialization_options: Value,
    pub configuration: Value,
    pub startup_timeout: Duration,
    pub request_timeout: Duration,
    pub shutdown_timeout: Duration,
    pub cancel_grace: Duration,
    pub max_message_bytes: usize,
    pub max_document_bytes: usize,
}

pub struct StdioProvider {
    options: StdioOptions,
    host: Arc<dyn Host>,
    subprocess: Arc<dyn InteractiveProvider>,
    pool: Mutex<Pool>,
    disposal: AsyncMutex<()>,
}

#[derive(Default)]
struct Pool {
    disposed: bool,
    workspaces: BTreeMap<PathBuf, Arc<AsyncMutex<Option<Session>>>>,
}

struct Session {
    connection: Arc<Connection>,
    capabilities: Map<String, Value>,
}

struct QueryGuard<'a>(Option<&'a Connection>);
impl Drop for QueryGuard<'_> {
    fn drop(&mut self) {
        if let Some(connection) = self.0 {
            connection.terminate();
        }
    }
}

impl StdioProvider {
    pub fn new(
        options: StdioOptions,
        host: Arc<dyn Host>,
        subprocess: Arc<dyn InteractiveProvider>,
    ) -> Self {
        Self {
            options,
            host,
            subprocess,
            pool: Mutex::new(Pool::default()),
            disposal: AsyncMutex::new(()),
        }
    }

    pub async fn dispose(&self) -> Result<(), LspError> {
        let _dispose = self.disposal.lock().await;
        let workspaces = {
            let mut pool = self.pool.lock().expect("LSP workspace pool");
            pool.disposed = true;
            pool.workspaces.values().cloned().collect::<Vec<_>>()
        };
        let mut failure = None;
        for workspace in workspaces {
            let mut current = workspace.lock().await;
            if let Some(session) = current.as_ref() {
                if let Err(error) = self.shutdown(session).await {
                    failure.get_or_insert(error);
                }
                current.take();
            }
        }
        self.pool
            .lock()
            .expect("LSP workspace pool")
            .workspaces
            .clear();
        failure.map_or(Ok(()), Err)
    }

    async fn start(
        &self,
        workspace: &Workspace,
        token: &CancellationToken,
    ) -> Result<Session, LspError> {
        if token.is_cancelled() {
            return Err(aborted());
        }
        let child = self
            .subprocess
            .spawn_interactive(SpawnSpec {
                program: self.options.command.clone(),
                args: self.options.args.clone(),
                cwd: workspace.path.clone(),
                env: self.options.env.clone(),
                stdin: None,
                stdout_limit: 0,
                stderr_limit: 0,
                drain_grace: self.options.cancel_grace,
                cancellation: Default::default(),
                deadline: None,
            })
            .map_err(|error| {
                LspError::new(
                    "LSP_SPAWN_FAILED",
                    format!("language server process failed: {error}"),
                )
            })?;
        let connection = Connection::new(
            child,
            self.options.configuration.clone(),
            self.options.request_timeout,
            self.options.max_message_bytes,
        );
        let start = async {
            let params = json!({"processId":null,"rootUri":workspace.uri,
                "workspaceFolders":[{"uri":workspace.uri,"name":"workspace"}],
                "capabilities":{
                    "general":{"positionEncodings":["utf-16"]},
                    "workspace":{"workspaceFolders":true,"configuration":true},
                    "textDocument":{"synchronization":{"dynamicRegistration":false},
                        "hover":{"contentFormat":["markdown","plaintext"]},
                        "definition":{"linkSupport":true},"implementation":{"linkSupport":true},"references":{}}
                },"initializationOptions":self.options.initialization_options});
            let result = connection
                .request(
                    "initialize",
                    params,
                    token,
                    self.options.startup_timeout,
                    self.options.cancel_grace,
                    "LSP_STARTUP_TIMEOUT",
                )
                .await?;
            let caps = translate::initialize_capabilities(&result)?.clone();
            connection.notify("initialized", json!({})).await?;
            Ok(caps)
        };
        let result = tokio::select! {
            biased;
            () = token.cancelled() => Err(aborted()),
            result = tokio::time::timeout(self.options.startup_timeout, start) => result.unwrap_or_else(|_| Err(
                LspError::new("LSP_STARTUP_TIMEOUT","language server initialize timed out"))),
        };
        match result {
            Ok(capabilities) => Ok(Session {
                connection,
                capabilities,
            }),
            Err(error) => {
                connection.finish().await?;
                Err(error)
            }
        }
    }

    async fn shutdown(&self, session: &Session) -> Result<(), LspError> {
        let connection = &session.connection;
        if !connection.is_closed() {
            let _ = tokio::time::timeout(self.options.shutdown_timeout, async {
                connection
                    .request(
                        "shutdown",
                        Value::Null,
                        &CancellationToken::new(),
                        self.options.shutdown_timeout,
                        self.options.cancel_grace,
                        "LSP_SHUTDOWN",
                    )
                    .await?;
                connection.notify("exit", Value::Null).await?;
                connection.wait().await;
                Ok::<_, LspError>(())
            })
            .await;
        }
        connection.finish().await
    }

    async fn run(
        &self,
        session: &Session,
        workspace: &Workspace,
        request: &Query,
        language: &str,
        document: &Document,
        token: &CancellationToken,
    ) -> Result<QueryResult, LspError> {
        if !translate::supports_operation(&session.capabilities, request.operation) {
            return Err(LspError::new(
                "LSP_UNSUPPORTED_OPERATION",
                format!(
                    "server does not support {}",
                    operation_name(request.operation)
                ),
            ));
        }
        if !translate::supports_transient_open(&session.capabilities) {
            return Err(LspError::new(
                "LSP_UNSUPPORTED_OPERATION",
                "server does not support the transient textDocument/didOpen this host requires",
            ));
        }
        if token.is_cancelled() {
            return Err(aborted());
        }
        let conn = &session.connection;
        let mut guard = QueryGuard(Some(conn));
        let open = conn.notify(
            "textDocument/didOpen",
            json!({"textDocument":{"uri":document.uri,
            "languageId":language,"version":1,"text":document.text}}),
        );
        tokio::select! {
            biased;
            () = token.cancelled() => return Err(aborted()),
            result = open => result?,
        }
        let mut params = json!({"textDocument":{"uri":document.uri},"position":request.position});
        if request.operation == Operation::FindReferences {
            params["context"] = json!({"includeDeclaration":true});
        }
        let result = conn
            .request(
                translate::method(request.operation),
                params,
                token,
                self.options.request_timeout,
                self.options.cancel_grace,
                "LSP_REQUEST_TIMEOUT",
            )
            .await;
        if !conn.is_closed() {
            let _ = conn
                .notify(
                    "textDocument/didClose",
                    json!({"textDocument":{"uri":document.uri}}),
                )
                .await;
        }
        guard.0 = None;
        let result = result?;
        match request.operation {
            Operation::Hover => Ok(QueryResult::Hover {
                hover: translate::normalize_hover(Some(&result))?,
            }),
            _ => Ok(QueryResult::Locations {
                locations: translate::normalize_locations(Some(&result))?,
                resolved_workspace_uri: workspace.uri.clone(),
            }),
        }
    }
}

fn operation_name(operation: Operation) -> &'static str {
    match operation {
        Operation::GoToDefinition => "goToDefinition",
        Operation::FindReferences => "findReferences",
        Operation::GoToImplementation => "goToImplementation",
        Operation::Hover => "hover",
    }
}

#[async_trait]
impl Provider for StdioProvider {
    fn id(&self) -> &ProviderId {
        &self.options.id
    }

    fn extensions(&self) -> &BTreeMap<String, String> {
        &self.options.extensions
    }

    async fn query(
        &self,
        query: Query,
        language_id: &str,
        token: &CancellationToken,
    ) -> Result<QueryResult, LspError> {
        let disposed = || LspError::new("LSP_DISPOSED", "LSP provider was disposed");
        if token.is_cancelled() {
            return Err(aborted());
        }
        let workspace = self.host.workspace(&query.workspace_root, token).await?;
        let document = self
            .host
            .document(
                &workspace,
                &query.file_path,
                self.options.max_document_bytes,
                token,
            )
            .await?;
        if document.text.len() > self.options.max_document_bytes {
            return Err(LspError::new(
                "FS_TOO_LARGE",
                format!(
                    "source \"{}\" exceeds the {}-byte limit",
                    query.file_path, self.options.max_document_bytes
                ),
            ));
        }
        let slot = {
            let mut pool = self.pool.lock().expect("LSP workspace pool");
            if pool.disposed {
                return Err(disposed());
            }
            pool.workspaces
                .entry(workspace.path.clone())
                .or_default()
                .clone()
        };
        let mut slot = tokio::select! {
            biased;
            () = token.cancelled() => return Err(aborted()),
            slot = slot.lock() => slot,
        };
        if self.pool.lock().expect("LSP workspace pool").disposed {
            return Err(disposed());
        }
        if slot
            .as_ref()
            .is_some_and(|session| session.connection.is_closed())
            && let Some(session) = slot.take()
        {
            session.connection.finish().await?;
        }
        if slot.is_none() {
            *slot = Some(self.start(&workspace, token).await?);
        }
        let session = slot.as_ref().expect("initialized LSP workspace");
        let result = self
            .run(session, &workspace, &query, language_id, &document, token)
            .await;
        if session.connection.is_closed() {
            session.connection.finish().await?;
            slot.take();
        }
        result
    }
}
