//! Discover tab of the Plugins page: browse configured plugin market indexes,
//! read an entry's page, and install or update a version.
//!
//! Native port of `packages/client/ui-plugin-market/src/client/`:
//! - [`model`] carries the JSON-safe wire records of the `pluginMarket` Remote
//!   namespace (`packages/boot/plugin-market/src/types.ts`).
//! - [`git_source`] is the Git index address syntax shared with the Host
//!   (`packages/util/plugin-market-index/src/source.ts`).
//! - [`presentation`] is the pure query/display helper layer
//!   (`presentation.ts`).
//! - [`store`] owns the `DiscoverController` reads and source edits
//!   (`market-store.ts`), generic over narrow remote facades documented there.
//! - [`view`] renders the section, toolbar, cards, entry page, and dialogs in
//!   native GPUI with the pixel metrics of `DiscoverSection.module.css`.
//! - `keys` plus the `locale_*` tables carry the eight dictionaries of
//!   `locales.ts`; [`locales`] resolves and interpolates them.

pub mod git_source;
pub mod keys;
mod locale_de;
mod locale_en;
mod locale_es;
mod locale_fr;
mod locale_ja;
mod locale_pt;
mod locale_ru;
mod locale_zh;
pub mod locales;
pub mod model;
pub mod presentation;
pub mod store;
pub mod view;

#[cfg(test)]
mod tests;
