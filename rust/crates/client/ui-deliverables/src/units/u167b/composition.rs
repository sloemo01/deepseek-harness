//! Plugin-composition surface, ported from `client/index.ts`.
//!
//! The oracle's `apply` registers the dictionaries, the turn-tail entry, the
//! `present` tool row, the review tab type and body, the connection-reset
//! forwarding, and provides the `chatFileMentions` service. Cordis and the
//! slot/sidebar/conversation registries are cross-lane dependencies, so the
//! native port exposes the narrow [`DeliverablesRegistry`] seam: one method
//! per oracle registration, disposers in registration order, and a drop that
//! removes every contribution exactly as Cordis effects did.

pub use crate::units::u167a::registration::{
    ChangesReviewDefinition, DeliverablesRegistry, FileMentionResolution, OpenFile, Registration,
    create_review_state, init_foundation, register, reset_connection, resolve_chat_file_mention,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u167a::foundation::Locale;

    struct RecordingRegistry {
        log: Vec<&'static str>,
    }

    impl DeliverablesRegistry for RecordingRegistry {
        fn register_locale(
            &mut self,
            _namespace: &'static str,
            _lookup: fn(Locale, &str) -> Option<&'static str>,
        ) -> Box<dyn FnOnce()> {
            self.log.push("locale");
            Box::new(|| {})
        }
        fn register_turn_tail(&mut self) -> Box<dyn FnOnce()> {
            self.log.push("tail");
            Box::new(|| {})
        }
        fn register_present_tool_row(&mut self) -> Box<dyn FnOnce()> {
            self.log.push("row");
            Box::new(|| {})
        }
        fn register_review_tab_type(&mut self) -> Box<dyn FnOnce()> {
            self.log.push("type");
            Box::new(|| {})
        }
        fn register_review_tab_body(&mut self) -> Box<dyn FnOnce()> {
            self.log.push("body");
            Box::new(|| {})
        }
        fn provide_file_mentions(&mut self) -> Box<dyn FnOnce()> {
            self.log.push("mentions");
            Box::new(|| {})
        }
    }

    #[test]
    fn register_installs_every_oracle_contribution() {
        let mut registry = RecordingRegistry { log: Vec::new() };
        let registration = register(&mut registry);
        assert_eq!(
            registry.log,
            ["locale", "tail", "row", "type", "body", "mentions"]
        );
        drop(registration);
    }
}
