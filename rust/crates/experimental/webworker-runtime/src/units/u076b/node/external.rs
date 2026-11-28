//! External package replacement faces bundled into the worker.

use serde_json::Value;

use super::super::error::{NodeError, not_available_error, unavailable};
use super::internal::InternalModuleSurface;

/// Exact package or subpath specifiers served from the worker bundle, in oracle order.
pub const REPLACED_EXTERNAL_PACKAGES: [&str; 12] = [
    "@earendil-works/pi-ai",
    "@earendil-works/pi-coding-agent",
    "@vscode/ripgrep",
    "@deepseek-ai/libreoffice-kit",
    "@deepseek-ai/node-addon-system/flock",
    "koffi",
    "node-pty",
    "execa",
    "got",
    "node-addon-require-builtin",
    "sharp",
    "ws",
];

fn refuse<T>(module: &str, symbol: &str) -> Result<T, NodeError> {
    unavailable(module, symbol)
}

// execa
pub fn execa() -> Result<Value, NodeError> {
    refuse("execa", "execa")
}

// got
pub fn got_post() -> Result<Value, NodeError> {
    refuse("got", "post")
}

// @deepseek-ai/libreoffice-kit
pub async fn create_converter() -> Result<(), NodeError> {
    let mut error = not_available_error("@deepseek-ai/libreoffice-kit", "createConverter");
    // The kit contract replaces Node's platform code with its own availability code.
    error.code = Some("unavailable".into());
    Err(error)
}

// node-addon-require-builtin
pub fn require_builtin(module_id: &str) -> Result<InternalModuleSurface, NodeError> {
    super::internal::internal_module(module_id).ok_or_else(|| {
        not_available_error(
            "node-addon-require-builtin",
            &format!(
                "requireBuiltin({})",
                serde_json::to_string(module_id).unwrap_or_else(|_| "\"<invalid>\"".into())
            ),
        )
    })
}

// @deepseek-ai/node-addon-system/flock: the single-process write claim is enough.
pub async fn try_lock_exclusive(_fd: i32) -> Result<(), NodeError> {
    Ok(())
}

// node-pty
pub fn node_pty_spawn() -> Result<(), NodeError> {
    refuse("node-pty", "spawn")
}
pub fn node_pty_open() -> Result<(), NodeError> {
    refuse("node-pty", "open")
}

// @vscode/ripgrep
pub const RG_PATH: &str = "/dsh/bin/rg";

// sharp
pub fn sharp() -> Result<(), NodeError> {
    refuse("sharp", "default")
}

// @earendil-works/pi-coding-agent
const PI_MODULE: &str = "@earendil-works/pi-coding-agent";
pub fn pi_get_agent_dir() -> Result<(), NodeError> {
    refuse(PI_MODULE, "getAgentDir")
}
pub fn pi_init_theme() -> Result<(), NodeError> {
    refuse(PI_MODULE, "initTheme")
}
pub fn pi_create_agent_session_services() -> Result<(), NodeError> {
    refuse(PI_MODULE, "createAgentSessionServices")
}
pub fn pi_create_agent_session_from_services() -> Result<(), NodeError> {
    refuse(PI_MODULE, "createAgentSessionFromServices")
}
pub fn pi_create_bash_tool_definition() -> Result<(), NodeError> {
    refuse(PI_MODULE, "createBashToolDefinition")
}
pub fn pi_create_mcp_extension() -> Result<(), NodeError> {
    refuse(PI_MODULE, "createMcpExtension")
}
pub fn pi_define_tool() -> Result<(), NodeError> {
    refuse(PI_MODULE, "defineTool")
}
pub fn pi_resolve_cli_model() -> Result<(), NodeError> {
    refuse(PI_MODULE, "resolveCliModel")
}
pub fn pi_model_registry() -> Result<(), NodeError> {
    refuse(PI_MODULE, "ModelRegistry")
}
pub fn pi_project_trust_store() -> Result<(), NodeError> {
    refuse(PI_MODULE, "ProjectTrustStore")
}
pub fn pi_model_runtime() -> Result<(), NodeError> {
    refuse(PI_MODULE, "ModelRuntime")
}
pub fn pi_model_runtime_create() -> Result<(), NodeError> {
    refuse(PI_MODULE, "ModelRuntime.create")
}
pub fn pi_settings_manager() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SettingsManager")
}
pub fn pi_settings_manager_create() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SettingsManager.create")
}
pub fn pi_session_manager() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SessionManager")
}
pub fn pi_session_manager_create() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SessionManager.create")
}
pub fn pi_session_manager_open() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SessionManager.open")
}
pub fn pi_session_manager_in_memory() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SessionManager.inMemory")
}
pub fn pi_session_manager_list() -> Result<(), NodeError> {
    refuse(PI_MODULE, "SessionManager.list")
}

/// Node's websocket ready states, exposed statically by `ws`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WebSocketReadyState {
    Connecting = 0,
    Open = 1,
    Closing = 2,
    Closed = 3,
}

/// Client socket constructor. Construction itself is unavailable.
pub struct WebSocket;

impl WebSocket {
    pub const CONNECTING: u8 = 0;
    pub const OPEN: u8 = 1;
    pub const CLOSING: u8 = 2;
    pub const CLOSED: u8 = 3;

    pub fn connect() -> Result<Self, NodeError> {
        Err(NodeError::new(
            "web-preview: ws client sockets are not available in the worker host",
        ))
    }
}

/// Server whose construction succeeds because consumers build it in field
/// initializers; no connection event is ever emitted by the fake HTTP server.
#[derive(Debug, Default)]
pub struct WebSocketServer;

pub type CloseCallback = Box<dyn FnOnce() + Send>;

impl WebSocketServer {
    pub fn new() -> Self {
        Self
    }
    pub fn handle_upgrade(&self) -> Result<(), NodeError> {
        refuse("ws", "WebSocketServer.handleUpgrade")
    }
    pub fn emit(&self) -> Result<bool, NodeError> {
        refuse("ws", "WebSocketServer.emit")
    }
    /// Register a listener; nothing is ever emitted.
    pub fn on(self, _event: &str, _listener: impl Fn() + Send + 'static) -> Self {
        self
    }
    /// Close the server, invoking the completion callback immediately.
    pub fn close(&self, callback: Option<CloseCallback>) {
        if let Some(callback) = callback {
            callback();
        }
    }
}

pub type Server = WebSocketServer;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_external_contracts() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            assert_eq!(REPLACED_EXTERNAL_PACKAGES.len(), 12);
            assert_eq!(RG_PATH, "/dsh/bin/rg");
            assert_eq!(
                create_converter().await.unwrap_err().code.as_deref(),
                Some("unavailable")
            );
            let error = execa().unwrap_err();
            assert_eq!(
                error.message,
                "web-preview: execa.execa is not available in the worker host"
            );
            let server = WebSocketServer::new();
            let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let writer = called.clone();
            server.close(Some(Box::new(move || {
                writer.store(true, std::sync::atomic::Ordering::SeqCst);
            })));
            assert!(called.load(std::sync::atomic::Ordering::SeqCst));
        });
    }
}
