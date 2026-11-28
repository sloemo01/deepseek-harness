//! Real Host-backed implementation of the plugin-market client facade.
//!
//! The method names and positional-argument objects mirror the generated
//! Typert client. Only JSON encoding/decoding and Remote failure projection
//! live here; querying, compatibility, caching, and persistence remain Host
//! backend behavior.

use crate::units::u157a::{
    model::{MarketIndexSummary, MarketQuery, MarketSearchResult, PluginDetail, RemoteFailure},
    store::{NpmFileSource, PluginMarketRemote},
};
use async_trait::async_trait;
use dsh_client_connection::{HttpUnaryRpc, UnaryRpcError};
use serde_json::{Value, json};
use std::sync::Arc;

fn remote_failure(error: UnaryRpcError) -> RemoteFailure {
    match error {
        UnaryRpcError::Remote {
            code,
            message,
            details,
        } => RemoteFailure {
            code,
            message,
            details,
        },
        UnaryRpcError::Transport(message)
        | UnaryRpcError::HttpStatus {
            status: _,
            body: message,
        }
        | UnaryRpcError::Malformed(message) => RemoteFailure::new("connection/transport", message),
    }
}

/// Plugin-market facade connected to the real Host unary Remote transport.
pub struct HostPluginMarketRemote {
    rpc: Arc<HttpUnaryRpc>,
}

impl HostPluginMarketRemote {
    pub fn new(rpc: Arc<HttpUnaryRpc>) -> Self {
        Self { rpc }
    }

    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        endpoint: &str,
        args: Value,
    ) -> Result<T, RemoteFailure> {
        self.rpc
            .typert(endpoint, args)
            .await
            .map_err(remote_failure)
    }
}

#[async_trait(?Send)]
impl PluginMarketRemote for HostPluginMarketRemote {
    async fn list_indexes(&self) -> Result<Vec<MarketIndexSummary>, RemoteFailure> {
        self.call("pluginMarket/listIndexes", json!({})).await
    }

    async fn search(
        &self,
        url: &str,
        query: MarketQuery,
    ) -> Result<MarketSearchResult, RemoteFailure> {
        self.call(
            "pluginMarket/search",
            json!({
                "url": url,
                "query": query,
            }),
        )
        .await
    }

    async fn set_indexes(&self, urls: Vec<String>) -> Result<(), RemoteFailure> {
        let value: Value = self
            .call("pluginMarket/setIndexes", json!({ "urls": urls }))
            .await?;
        if value.is_null() {
            Ok(())
        } else {
            Err(RemoteFailure::new(
                "connection/malformed",
                "pluginMarket/setIndexes returned a value for void",
            ))
        }
    }

    async fn read_entry_detail(
        &self,
        url: &str,
        name: &str,
        version: &str,
        language: &str,
        refresh: bool,
        npm_file_sources: &[NpmFileSource],
    ) -> Result<PluginDetail, RemoteFailure> {
        let sources = npm_file_sources
            .iter()
            .map(|source| source.wire())
            .collect::<Vec<_>>();
        self.call(
            "pluginMarket/readEntryDetail",
            json!({
                "url": url,
                "name": name,
                "version": version,
                "language": language,
                "options": {
                    "refresh": refresh,
                    "npmFileSources": sources,
                },
            }),
        )
        .await
    }
}
