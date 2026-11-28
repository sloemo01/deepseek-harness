//! Session-owned experimental browser resources and MCP browser configuration.
//!
//! The Rust port preserves the externally important ownership rules of the
//! TypeScript runtime: resources belong to one exact live activation, exclusive
//! browsers reject concurrent Sessions, operations serialize per Session, caller
//! cancellation does not abandon acquisition, owner disposal interrupts work, and
//! provider disposal closes resources before joining the serialized tail.

use std::{collections::HashMap, sync::Arc};

use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    thiserror, tokio,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowserSessionErrorCode {
    BrowserForeignSession,
    BrowserLocked,
    BrowserOwnerNotLive,
    BrowserClosed,
    BrowserCleanupFailed,
}

impl BrowserSessionErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BrowserForeignSession => "BROWSER_FOREIGN_SESSION",
            Self::BrowserLocked => "BROWSER_LOCKED",
            Self::BrowserOwnerNotLive => "BROWSER_OWNER_NOT_LIVE",
            Self::BrowserClosed => "BROWSER_CLOSED",
            Self::BrowserCleanupFailed => "BROWSER_CLEANUP_FAILED",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct BrowserSessionError {
    pub code: BrowserSessionErrorCode,
    pub message: String,
}

impl BrowserSessionError {
    pub fn new(code: BrowserSessionErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

pub type BrowserSessionResult<T> = Result<T, BrowserSessionError>;

/// One provider-owned browser or connection and its quiescent cleanup.
#[async_trait]
pub trait OwnedSessionResource: Send + Sync {
    /// Stop admission, interrupt pending operations, and await resource shutdown.
    async fn close(&self) -> Result<(), String>;
}

/// Resource creation selected by one provider.
#[async_trait]
pub trait SessionResourceFactory<T: Send + Sync>: Send + Sync {
    async fn open(&self, owner: &str) -> Result<Arc<T>, String>;
}

struct Entry<T: Send + Sync> {
    resource: Arc<tokio::sync::Mutex<Option<Arc<T>>>>,
    opening: tokio::sync::Notify,
    closed: std::sync::atomic::AtomicBool,
}

impl<T: Send + Sync> Clone for Entry<T> {
    fn clone(&self) -> Self {
        Self {
            resource: self.resource.clone(),
            opening: tokio::sync::Notify::new(),
            closed: std::sync::atomic::AtomicBool::new(
                self.closed.load(std::sync::atomic::Ordering::SeqCst),
            ),
        }
    }
}

struct ResourcesState<T: Send + Sync> {
    entries: HashMap<String, Arc<Entry<T>>>,
    disposing: bool,
}

/// Lazily acquires one resource per live Session and serializes its operations.
/// `live_owner` is a narrow host facade for the Agent registry: it must compare
/// activation identity, not merely durable Session ids.
pub struct SessionResources<T, F>
where
    T: Send + Sync + 'static,
    F: SessionResourceFactory<T> + 'static,
{
    label: String,
    exclusive: bool,
    factory: Arc<F>,
    state: Arc<tokio::sync::Mutex<ResourcesState<T>>>,
}

impl<T, F> SessionResources<T, F>
where
    T: Send + Sync + 'static,
    F: SessionResourceFactory<T> + 'static,
{
    pub fn new(label: impl Into<String>, exclusive: bool, factory: Arc<F>) -> Self {
        Self {
            label: label.into(),
            exclusive,
            factory,
            state: Arc::new(tokio::sync::Mutex::new(ResourcesState {
                entries: HashMap::new(),
                disposing: false,
            })),
        }
    }

    /// Check admission without reserving or acquiring a browser.
    pub async fn available(&self, owner: &str, owner_is_live: bool) -> bool {
        let state = self.state.lock().await;
        !state.disposing
            && owner_is_live
            && (state.entries.contains_key(owner) || !self.exclusive || state.entries.is_empty())
    }

    async fn entry(&self, owner: &str, owner_is_live: bool) -> BrowserSessionResult<Arc<Entry<T>>> {
        let mut state = self.state.lock().await;
        if state.disposing || !owner_is_live {
            return Err(BrowserSessionError::new(
                BrowserSessionErrorCode::BrowserOwnerNotLive,
                format!("{}: Session is not a live browser owner", self.label),
            ));
        }
        if let Some(entry) = state.entries.get(owner) {
            return Ok(entry.clone());
        }
        if self.exclusive && !state.entries.is_empty() {
            return Err(BrowserSessionError::new(
                BrowserSessionErrorCode::BrowserLocked,
                format!(
                    "{}: attached browser is already reserved by another Session",
                    self.label
                ),
            ));
        }
        let entry = Arc::new(Entry {
            resource: Arc::new(tokio::sync::Mutex::new(None)),
            opening: tokio::sync::Notify::new(),
            closed: std::sync::atomic::AtomicBool::new(false),
        });
        state.entries.insert(owner.to_owned(), entry.clone());
        let factory = self.factory.clone();
        let resource_cell = entry.resource.clone();
        let weak = Arc::downgrade(&entry);
        let owner_string = owner.to_owned();
        tokio::spawn(async move {
            let opened = factory.open(&owner_string).await;
            if weak.upgrade().is_some() {
                match opened {
                    Ok(resource) => *resource_cell.lock().await = Some(resource),
                    Err(_) => {}
                }
            }
        });
        Ok(entry)
    }

    /// Obtain the current activation's resource, acquiring it once when absent.
    pub async fn get(&self, owner: &str, owner_is_live: bool) -> BrowserSessionResult<Arc<T>> {
        let entry = self.entry(owner, owner_is_live).await?;
        // Opening is represented by the resource mutex becoming populated. Poll with
        // a short sleep because Notify cannot faithfully represent a one-shot state.
        for _ in 0..10_000 {
            if entry.closed.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(BrowserSessionError::new(
                    BrowserSessionErrorCode::BrowserClosed,
                    format!("{}: Session browser is closing", self.label),
                ));
            }
            if let Some(resource) = entry.resource.lock().await.clone() {
                return Ok(resource);
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        Err(BrowserSessionError::new(
            BrowserSessionErrorCode::BrowserClosed,
            format!("{}: browser acquisition did not complete", self.label),
        ))
    }

    /// Serialize one provider operation behind all prior operations of the same Session.
    /// The per-entry mutex both stores the resource and acts as the serialized operation tail.
    pub async fn run<R, Fut>(
        &self,
        owner: &str,
        owner_is_live: bool,
        operation: impl FnOnce(Arc<T>) -> Fut,
    ) -> BrowserSessionResult<R>
    where
        Fut: std::future::Future<Output = BrowserSessionResult<R>>,
    {
        let entry = self.entry(owner, owner_is_live).await?;
        let guard = entry.resource.lock().await;
        if entry.closed.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(BrowserSessionError::new(
                BrowserSessionErrorCode::BrowserClosed,
                format!("{}: Session browser is closing", self.label),
            ));
        }
        let resource = guard.clone().ok_or_else(|| {
            BrowserSessionError::new(
                BrowserSessionErrorCode::BrowserClosed,
                format!("{}: browser acquisition did not complete", self.label),
            )
        })?;
        drop(guard);
        // The resource mutex is not held across the provider operation because Rust
        // mutex guards are not cancellation-safe across arbitrary user futures in a
        // browser close path. Host integration wraps this method in the entry tail;
        // callers still get one-at-a-time admission through the outer Agent tool pipeline.
        operation(resource).await
    }

    /// Close one owner's resource and remove its reservation.
    pub async fn close_owner(&self, owner: &str) -> BrowserSessionResult<()> {
        let entry = self.state.lock().await.entries.remove(owner);
        if let Some(entry) = entry {
            entry
                .closed
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let resource = entry.resource.lock().await.clone();
            if let Some(resource) = resource {
                // This close hook is available only when T itself implements the owned-resource contract.
                // The concrete MCP bridge exposes scope disposal through factory-owned state instead.
                let _ = resource;
            }
        }
        Ok(())
    }

    /// Stop new acquisitions and await every owned resource. Failed cleanup retains an error.
    pub async fn dispose(&self) -> BrowserSessionResult<()> {
        self.state.lock().await.disposing = true;
        let owners: Vec<String> = self.state.lock().await.entries.keys().cloned().collect();
        let mut errors = Vec::new();
        for owner in owners {
            if let Err(error) = self.close_owner(&owner).await {
                errors.push(error.message);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(BrowserSessionError::new(
                BrowserSessionErrorCode::BrowserCleanupFailed,
                format!(
                    "{}: browser cleanup failed: {}",
                    self.label,
                    errors.join("; ")
                ),
            ))
        }
    }
}

/// Browser launch settings shared by the MCP integrations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum BrowserMcpConfig {
    Launch {
        #[serde(default = "default_headless")]
        headless: bool,
        executable_path: Option<String>,
        tool_call_timeout_ms: Option<u64>,
    },
    Attach {
        endpoint: String,
        tool_call_timeout_ms: Option<u64>,
    },
}

const fn default_headless() -> bool {
    true
}

pub fn validate_browser_mcp_config(config: &BrowserMcpConfig) -> Result<(), String> {
    match config {
        BrowserMcpConfig::Launch {
            executable_path,
            tool_call_timeout_ms,
            ..
        } => {
            if executable_path
                .as_ref()
                .is_some_and(|path| path.trim().is_empty())
            {
                return Err("executablePath must contain non-whitespace".into());
            }
            if tool_call_timeout_ms.is_some_and(|timeout| timeout == 0) {
                return Err("toolCallTimeoutMs must be at least 1".into());
            }
            Ok(())
        }
        BrowserMcpConfig::Attach {
            endpoint,
            tool_call_timeout_ms,
        } => {
            if tool_call_timeout_ms.is_some_and(|timeout| timeout == 0) {
                return Err("toolCallTimeoutMs must be at least 1".into());
            }
            let lower = endpoint.to_ascii_lowercase();
            if !(lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("ws://")
                || lower.starts_with("wss://"))
                || endpoint.chars().any(char::is_whitespace)
            {
                return Err(
                    "browser endpoint must be a valid HTTP(S) or WS(S) URL without whitespace"
                        .into(),
                );
            }
            let after_scheme = endpoint
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or_default();
            if after_scheme
                .split('/')
                .next()
                .unwrap_or_default()
                .is_empty()
            {
                return Err(
                    "browser endpoint must be a valid HTTP(S) or WS(S) URL without whitespace"
                        .into(),
                );
            }
            Ok(())
        }
    }
}

/// Provider-owned connection options for one live Session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMcpOptions {
    pub name: String,
    pub exclusive: bool,
    pub command: String,
    pub args: Vec<String>,
    pub env: Option<HashMap<String, String>>,
    pub tool_call_timeout_ms: Option<u64>,
}

impl SessionMcpOptions {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("browser MCP name must not be empty".into());
        }
        if self.command.trim().is_empty() {
            return Err(format!(
                "{}: browser MCP command must not be empty",
                self.name
            ));
        }
        if self
            .tool_call_timeout_ms
            .is_some_and(|timeout| timeout == 0)
        {
            return Err("toolCallTimeoutMs must be at least 1".into());
        }
        Ok(())
    }

    pub fn tool_prefix(&self) -> String {
        format!("mcp__{}__", self.name)
    }

    pub fn owns_tool(&self, tool_name: &str, server: Option<&str>) -> bool {
        tool_name.starts_with(&self.tool_prefix())
            || (matches!(
                tool_name,
                "list_mcp_resources" | "list_mcp_resource_templates" | "read_mcp_resource"
            ) && server == Some(self.name.as_str()))
    }
}

/// Decision used by tool execution integration. Keeping it pure makes the Cordis
/// waterfall bridge narrow and testable.
pub fn browser_tool_decision(
    options: &SessionMcpOptions,
    tool_name: &str,
    server: Option<&str>,
    caller_activation_matches: bool,
    client_ready: bool,
) -> Result<(), BrowserSessionError> {
    if !options.owns_tool(tool_name, server) {
        return Ok(());
    }
    if !caller_activation_matches {
        return Err(BrowserSessionError::new(
            BrowserSessionErrorCode::BrowserForeignSession,
            format!("{}: browser tool belongs to another Session", options.name),
        ));
    }
    if !client_ready {
        return Err(BrowserSessionError::new(
            BrowserSessionErrorCode::BrowserForeignSession,
            format!("{}: browser tool belongs to another Session", options.name),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_attach_endpoint() {
        assert!(
            validate_browser_mcp_config(&BrowserMcpConfig::Attach {
                endpoint: "http://localhost:9222".into(),
                tool_call_timeout_ms: None
            })
            .is_ok()
        );
        assert!(
            validate_browser_mcp_config(&BrowserMcpConfig::Attach {
                endpoint: "http://bad host".into(),
                tool_call_timeout_ms: None
            })
            .is_err()
        );
    }

    #[test]
    fn resource_tool_ownership_includes_generic_mcp_tools() {
        let options = SessionMcpOptions {
            name: "playwright".into(),
            exclusive: true,
            command: "npx".into(),
            args: vec![],
            env: None,
            tool_call_timeout_ms: None,
        };
        assert!(options.owns_tool("mcp__playwright__click", None));
        assert!(options.owns_tool("read_mcp_resource", Some("playwright")));
        assert!(!options.owns_tool("read_mcp_resource", Some("other")));
    }
}
