//! The source-Session list shared by share records and fork state.
//!
//! Behavior port of `host/source-sessions.ts`. A share carries one or more source
//! Sessions, primary first; code that needs the single Session a wire field or a page
//! target names reads [`primary_session_id_of`] instead of keeping a second copy of that
//! id on the record.

/// Anything that carries a share's source Session ids, primary first.
pub trait SourceSessionIds {
    fn session_ids(&self) -> &[String];
}

impl SourceSessionIds for Vec<String> {
    fn session_ids(&self) -> &[String] {
        self.as_slice()
    }
}

impl SourceSessionIds for [String] {
    fn session_ids(&self) -> &[String] {
        self
    }
}

/// Read the primary source Session of a share.
///
/// Every stored and constructed share carries at least one source; an empty list is a
/// caller defect, exactly as the oracle throws rather than guessing.
pub fn primary_session_id_of(share: &impl SourceSessionIds) -> &str {
    share
        .session_ids()
        .first()
        .map(String::as_str)
        .expect("a share must carry at least one source Session")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_is_the_first_source() {
        let ids = vec!["one".to_owned(), "two".to_owned()];
        assert_eq!(primary_session_id_of(&ids), "one");
    }

    #[test]
    #[should_panic(expected = "a share must carry at least one source Session")]
    fn empty_source_list_is_a_caller_defect() {
        let ids: Vec<String> = Vec::new();
        primary_session_id_of(&ids);
    }
}
