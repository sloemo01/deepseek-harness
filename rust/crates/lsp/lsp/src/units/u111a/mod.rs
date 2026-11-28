use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock, Weak};
use thiserror::Error;
pub use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProviderId(pub String);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    GoToDefinition,
    FindReferences,
    GoToImplementation,
    Hover,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Position {
    pub line: u64,
    pub character: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug)]
pub struct Query {
    pub operation: Operation,
    pub file_path: String,
    pub position: Position,
    pub workspace_root: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Hover {
    pub contents: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<Range>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QueryResult {
    Locations {
        locations: Vec<Location>,
        resolved_workspace_uri: String,
    },
    Hover {
        hover: Option<Hover>,
    },
}

#[derive(Debug, Error)]
#[error("{message}")]
pub struct LspError {
    pub code: &'static str,
    pub message: String,
}

impl LspError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> &ProviderId;
    fn extensions(&self) -> &BTreeMap<String, String>;
    async fn query(
        &self,
        query: Query,
        language_id: &str,
        cancellation: &CancellationToken,
    ) -> Result<QueryResult, LspError>;
}

#[derive(Clone)]
struct Route {
    provider: Arc<dyn Provider>,
    language_id: String,
}

#[derive(Default)]
struct Routes {
    ids: BTreeSet<ProviderId>,
    extensions: BTreeMap<String, Route>,
}

#[derive(Default)]
pub struct Service {
    routes: Arc<RwLock<Routes>>,
}

pub struct Registration {
    routes: Weak<RwLock<Routes>>,
    id: ProviderId,
    extensions: Vec<String>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(registry) = self.routes.upgrade() {
            let mut routes = registry.write().expect("LSP registry lock");
            routes.ids.remove(&self.id);
            let removed: Vec<_> = self
                .extensions
                .iter()
                .filter_map(|extension| routes.extensions.remove(extension))
                .collect();
            drop(routes);
            drop(removed);
        }
    }
}

impl Service {
    pub fn register(&self, provider: Arc<dyn Provider>) -> Result<Registration, LspError> {
        let invalid = |message| LspError::new("LSP_INVALID_PROVIDER", message);
        let conflict = |message| LspError::new("LSP_CONFLICT", message);
        let id = provider.id().clone();
        let name = &id.0;
        if name.trim().is_empty() {
            return Err(invalid(
                "an LSP provider id must be a non-empty string".into(),
            ));
        }
        let extensions = provider.extensions();
        let mut routes = self.routes.write().expect("LSP registry lock");
        if routes.ids.contains(&id) {
            return Err(conflict(format!(
                "an LSP provider with id \"{name}\" is already registered"
            )));
        }
        if extensions.is_empty() {
            return Err(invalid(format!(
                "LSP provider \"{name}\" registers no file extensions"
            )));
        }
        let mut pending = BTreeMap::new();
        for (raw, language) in extensions {
            let lower = raw.to_lowercase();
            let suffix = lower.strip_prefix('.').unwrap_or(&lower);
            if suffix.is_empty() || suffix.contains(['.', '/', '\\']) {
                return Err(invalid(format!(
                    "LSP provider \"{name}\" maps an invalid extension \"{raw}\""
                )));
            }
            let extension = format!(".{suffix}");
            if language.trim().is_empty() {
                return Err(invalid(format!(
                    "LSP provider \"{name}\" maps extension \"{extension}\" to an empty language id"
                )));
            }
            if pending
                .insert(
                    extension.clone(),
                    Route {
                        provider: Arc::clone(&provider),
                        language_id: language.clone(),
                    },
                )
                .is_some()
            {
                return Err(invalid(format!(
                    "LSP provider \"{name}\" maps extension \"{extension}\" more than once"
                )));
            }
        }
        for extension in pending.keys() {
            if routes.extensions.contains_key(extension) {
                return Err(conflict(format!(
                    "extension \"{extension}\" is already handled by another LSP provider"
                )));
            }
        }
        let extensions = pending.keys().cloned().collect();
        routes.ids.insert(id.clone());
        routes.extensions.extend(pending);
        Ok(Registration {
            routes: Arc::downgrade(&self.routes),
            id,
            extensions,
        })
    }

    pub async fn query(
        &self,
        query: Query,
        cancellation: &CancellationToken,
    ) -> Result<QueryResult, LspError> {
        let route = self
            .routes
            .read()
            .expect("LSP registry lock")
            .extensions
            .get(&final_extension(&query.file_path))
            .cloned()
            .ok_or_else(|| {
                LspError::new(
                    "LSP_UNAVAILABLE",
                    format!("no LSP provider handles \"{}\"", query.file_path),
                )
            })?;
        route
            .provider
            .query(query, &route.language_id, cancellation)
            .await
    }
}

pub fn final_extension(path: &str) -> String {
    let base = path.rsplit(['/', '\\']).next().unwrap_or_default();
    match base.rfind('.') {
        Some(index) if index > 0 => base[index..].to_lowercase(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(ProviderId, BTreeMap<String, String>);

    #[async_trait]
    impl Provider for Fixture {
        fn id(&self) -> &ProviderId {
            &self.0
        }
        fn extensions(&self) -> &BTreeMap<String, String> {
            &self.1
        }
        async fn query(
            &self,
            _: Query,
            language_id: &str,
            _: &CancellationToken,
        ) -> Result<QueryResult, LspError> {
            Ok(QueryResult::Hover {
                hover: Some(Hover {
                    contents: language_id.into(),
                    range: None,
                }),
            })
        }
    }

    fn fixture(id: &str, extensions: &[&str]) -> Arc<dyn Provider> {
        Arc::new(Fixture(
            ProviderId(id.into()),
            extensions
                .iter()
                .map(|extension| (extension.to_string(), "typescript".into()))
                .collect(),
        ))
    }

    #[tokio::test]
    async fn registration_reserves_extensions_atomically_and_releases_on_drop() {
        async fn query(service: &Service, file_path: &str) -> Result<QueryResult, LspError> {
            service
                .query(
                    Query {
                        operation: Operation::Hover,
                        file_path: file_path.into(),
                        position: Position {
                            line: 0,
                            character: 1,
                        },
                        workspace_root: "/".into(),
                    },
                    &CancellationToken::new(),
                )
                .await
        }
        let service = Service::default();
        assert_eq!(
            service.register(fixture("empty", &[])).err().unwrap().code,
            "LSP_INVALID_PROVIDER"
        );
        let registered = service.register(fixture("main", &[".TS"])).unwrap();
        assert_eq!(
            service
                .register(fixture("conflict", &[".abc", "ts"]))
                .err()
                .unwrap()
                .code,
            "LSP_CONFLICT"
        );
        assert_eq!(
            query(&service, "v.abc").await.unwrap_err().code,
            "LSP_UNAVAILABLE"
        );
        assert_eq!(
            query(&service, "dir\\file.d.TS").await.unwrap(),
            QueryResult::Hover {
                hover: Some(Hover {
                    contents: "typescript".into(),
                    range: None
                })
            }
        );
        assert_eq!(
            query(&service, ".ts").await.unwrap_err().code,
            "LSP_UNAVAILABLE"
        );
        drop(registered);
        assert_eq!(
            query(&service, "file.ts").await.unwrap_err().code,
            "LSP_UNAVAILABLE"
        );
        assert!(service.register(fixture("main", &["ts"])).is_ok());
    }
}
