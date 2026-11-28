//! Migration unit `u048c`: one file of the changes view and the review page layout.
//!
//! Rust port of `DiffFile.tsx` and `review-page/ReviewPage.module.css`: the
//! sticky file header with path, badges, line counts, and file actions; the
//! hunks unified or side by side with collapsed unchanged rows that expand;
//! annotation grouping and placement; and the review page's responsive
//! two-column layout semantics.

pub mod diff_file;
pub mod diff_file_ui;
pub mod review_page_style;
