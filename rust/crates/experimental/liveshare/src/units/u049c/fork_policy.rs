//! Who may fork a shared session, at which boundary, and under which permission ceiling.
//!
//! Migration of `host/fork-policy.ts`. The decision core — fork state, request, ceilings,
//! refusal order, and expiry judgement — is migrated once in `crate::units::u049d::fork`; this
//! module re-exports it and owns the viewer-tier parsing helpers the source file carries.

use serde_json::Value;

pub use crate::units::u049d::fork::{
    ForkCeiling, ForkDecision, ForkRefusal, ForkRequest, ForkShareState, ForkViewer, decide_fork,
    is_expired, read_only_fork_ceiling, write_fork_ceiling,
};
pub use crate::units::u049d::types::ViewerSessionMode;

/// Whether one mode includes writing the source session. True only for `write`.
pub fn mode_allows_session_write(mode: ViewerSessionMode) -> bool {
    matches!(mode, ViewerSessionMode::Write)
}

/// Read one mode from owner input, keeping the compatibility rules in one place.
///
/// Mirrors `parseSessionMode`: absent, null, and every non-mode value all read as no mode,
/// because every caller pairs this with its own typed refusal before storing anything.
pub fn parse_session_mode(input: Option<&Value>) -> Option<ViewerSessionMode> {
    match input {
        Some(Value::String(text)) if text == "view" => Some(ViewerSessionMode::View),
        Some(Value::String(text)) if text == "write" => Some(ViewerSessionMode::Write),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_write_allows_session_write() {
        assert!(!mode_allows_session_write(ViewerSessionMode::View));
        assert!(mode_allows_session_write(ViewerSessionMode::Write));
    }

    #[test]
    fn session_mode_parsing_matches_owner_input_rules() {
        assert_eq!(
            parse_session_mode(Some(&json!("view"))),
            Some(ViewerSessionMode::View)
        );
        assert_eq!(
            parse_session_mode(Some(&json!("write"))),
            Some(ViewerSessionMode::Write)
        );
        assert_eq!(parse_session_mode(Some(&json!("admin"))), None);
        assert_eq!(parse_session_mode(Some(&json!(1))), None);
        assert_eq!(parse_session_mode(Some(&Value::Null)), None);
        assert_eq!(parse_session_mode(None), None);
    }

    #[test]
    fn fork_decision_refusal_order_matches_the_source() {
        let share = ForkShareState {
            share_id: "s".into(),
            session_ids: vec!["source".into()],
            allows_fork: true,
            viewer_admitted: true,
            session_mode: Some(ViewerSessionMode::View),
            stopped: false,
            expires_at: None,
            viewer_plugins: None,
            viewer_plugin_access: None,
        };
        let request = ForkRequest {
            share_id: "s".into(),
            source_session_id: "source".into(),
            at_seq: None,
            request_key: "key".into(),
        };
        let decision = decide_fork(Some(&share), &request, 0);
        assert!(decision.is_allowed());
        match decision {
            ForkDecision::Allowed {
                boundary,
                ceiling,
                request_key,
            } => {
                assert_eq!(boundary, 0);
                assert!(ceiling.read_only);
                assert_eq!(request_key, "key");
                assert!(ceiling.allowed_tools.iter().any(|tool| tool == "read"));
                assert!(!ceiling.allowed_tools.iter().any(|tool| tool == "write"));
                assert!(
                    ceiling
                        .denied_capabilities
                        .iter()
                        .any(|capability| capability == "bash")
                );
            }
            ForkDecision::Refused { .. } => panic!("expected an allowed decision"),
        }

        let stopped = ForkShareState {
            stopped: true,
            ..share.clone()
        };
        assert!(matches!(
            decide_fork(Some(&stopped), &request, 0),
            ForkDecision::Refused {
                code: ForkRefusal::ShareStopped,
                ..
            }
        ));
    }
}
