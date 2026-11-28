//! Migration unit `u048b`: the change request card and its overview rows.
//!
//! Rust port of `ChangeRequestCard.tsx` and `ChangeRequestOverview.tsx`:
//! the compact card of the Session panel with its state glyph, title, number,
//! checks outcome, per-fact rows (checks, review, merge state, changed lines,
//! linked issues), the merge action, and the actions menu; plus the overview
//! rows' grouping, outcome, and request logic.

pub mod card;
pub mod card_ui;
pub mod overview;
