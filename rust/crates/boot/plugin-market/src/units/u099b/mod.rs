//! Migration unit `u099b`: the plugin market Host reader.
//!
//! Rust port of `packages/boot/plugin-market` (all assigned oracle files):
//! index format validation and parsing, index source URL normalization, fuzzy search and
//! ordering, profile-specific listing annotation, detail document selection and caching, Git
//! partial-clone cache, single-file API/CDN file sources, the service core orchestration, and the
//! `plugin_market` tool's model-visible output shaping.

pub mod detail;
pub mod detail_files;
pub mod error;
pub mod index_format;
pub mod index_url;
pub mod listing;
pub mod npmsemver;
pub mod repository_cache;
pub mod search;
pub mod service;
pub mod tools;
pub mod types;

pub use error::{
    HarnessError, PLUGIN_MARKET_ERROR_CODES, PluginMarketError, PluginMarketErrorCode,
    plugin_market_tool_error,
};
pub use index_format::{
    IndexParseResult, MarketIndexError, market_install_target, parse_index_body, parse_market_index,
};
pub use index_url::{
    GitMarketIndexSource, RemoteError, git_market_index_source, is_git_market_index_source_address,
    normalize_index_url, parse_git_market_index_source,
};
pub use listing::{BundleInfo, listing_of, pinned_git_origin};
pub use search::{MarketSearch, search_terms};
pub use service::{PluginMarketConfig, PluginMarketCore, source_statuses};
pub use types::*;

#[cfg(test)]
mod tests;
