//! The `present` tool call row, ported from `client/PresentRow.tsx` and
//! `client/PresentRow.module.css`.
//!
//! The row is the tool-view contribution for `present` calls: the file-name
//! summary of the declared paths, the per-state copy (running, success,
//! error), and the inspect gesture. The model projection — call arguments,
//! result blocks, and the error shape — is unit-boundary visible here so the
//! composition adapter can feed the view from raw session events.

pub use crate::units::u167a::present_row::{
    Inspect, PresentCall, PresentModel, PresentResultBlock, PresentRowView, PresentState,
    PresentToolError, file_names,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_joins_the_declared_file_paths() {
        // The oracle joins the raw `path` spellings of the `files` argument
        // with ", " and falls back to the unparsed raw string.
        assert_eq!(
            file_names(r#"{"files":[{"path":"/w/a.md"},{"path":"/w/b.md"}]}"#),
            "/w/a.md, /w/b.md"
        );
        assert_eq!(file_names("not json"), "not json");
        assert_eq!(file_names(r#"{"other":1}"#), r#"{"other":1}"#);
    }
}
