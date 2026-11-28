//! Migration unit `u157b`: `PluginDetailSection.tsx` — a market entry's long
//! description, the Markdown document the Host reads for one listed version.
//!
//! - [`detail_section`] carries the oracle's pure state mapping
//!   (`detailDocumentState` over the market read), the copy assembly of
//!   `useDetailDocumentLabels`, the image-resolution rule, and the GPUI render
//!   adapter with the exact chrome metrics of `DetailDocument.module.css`
//!   (the shared primitive the section renders through).

pub mod detail_section;

#[cfg(test)]
mod tests;
