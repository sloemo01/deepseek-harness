//! Rust port of `packages/util/plugin-market-index` (unit `u075b`).
//!
//! Format-1 market index validation and Git-backed index address handling.
//! Validation drops unknown members exactly like the TypeScript reader,
//! normalizes absent plugin metadata, resolves icons against the index URL,
//! orders versions by descending SemVer precedence, and reports the first
//! violated rule with its JSON path.

mod index;
mod semver;
mod source;
#[cfg(test)]
mod tests;
mod types;

pub use index::{
    MAX_INLINE_ICON_BYTES, MarketIndexError, MarketInstallVersion, MarketInstallVersionView,
    market_install_target, parse_market_index,
};
pub use source::{
    GitMarketIndexSource, GitMarketIndexSourceError, git_market_index_source,
    is_git_market_index_source_address, parse_git_market_index_source,
};
pub use types::{
    MarketDeclaration, MarketEngines, MarketIndex, MarketIndexMetadata, MarketInstallTarget,
    MarketPlugin, MarketPluginMetadata, MarketRepository, MarketSortKeyDeclaration,
    MarketSortOrder, MarketSource, MarketVersion,
};
