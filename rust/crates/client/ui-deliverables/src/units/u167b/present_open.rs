//! Shared native-open status for delivery cards, the changed-files card, and
//! closing-message file mentions, ported from `client/present-open.ts`.
//!
//! The controller itself is the sibling unit's native port, re-exported here
//! because it is behaviorally exact; this unit owns the request-target
//! construction because the oracle builds the application query with
//! `encodeURIComponent`, whose escaping differs from the `URLSearchParams`
//! encoding the document coordinates use: space is `%20`, and `!'()*` stay
//! literal.

use std::collections::HashMap;

pub use crate::units::u167a::host::{
    PresentedHostState, PresentedOpenController, PresentedOpenFailure, PresentedOpenOutcome,
    PresentedOpenPhase,
};
use crate::units::u167a::wire::{PresentedAction, changed_file_url, presented_file_url};

/// Exact `encodeURIComponent` percent-encoding: every byte outside
/// `A-Za-z0-9-_.!~*'()` is `%XX` in uppercase hex; multibyte UTF-8 is encoded
/// per byte, matching the JavaScript specification the oracle relies on.
pub fn encode_uri_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The POST target of one native-open gesture on a coordinate URL already
/// carrying its `sessionId`/`seq`/`index` query: reveal appends
/// `&action=reveal`, an explicit application choice appends the
/// `encodeURIComponent`-escaped identifier, and the default open posts the
/// coordinate URL unchanged.
pub fn open_target_url(url: &str, action: PresentedAction, application: Option<&str>) -> String {
    if action == PresentedAction::Reveal {
        format!("{url}&action=reveal")
    } else if let Some(application) = application {
        format!("{url}&application={}", encode_uri_component(application))
    } else {
        url.to_owned()
    }
}

/// The open target of one declared file, exactly `present-open.ts`'s `open`.
pub fn presented_open_target(
    session_id: &str,
    seq: i64,
    index: i64,
    action: PresentedAction,
    application: Option<&str>,
) -> String {
    open_target_url(
        &presented_file_url(session_id, seq, index),
        action,
        application,
    )
}

/// The open target of one recorded changed file, exactly `openChanged`.
pub fn changed_open_target(
    session_id: &str,
    seq: i64,
    index: i64,
    action: PresentedAction,
    application: Option<&str>,
) -> String {
    open_target_url(
        &changed_file_url(session_id, seq, index),
        action,
        application,
    )
}

/// What one owning card surface publishes for a file URL, mirroring the
/// oracle's snapshot lookup `states[presentedFileUrl(...)]`.
pub fn phase_at(
    phases: &HashMap<String, PresentedOpenPhase>,
    url: &str,
) -> Option<PresentedOpenPhase> {
    phases.get(url).copied()
}

/// The `pending` owner-prop derivation both slots share: a file is pending
/// while its open or reveal request is in flight.
pub fn is_pending(phase: Option<PresentedOpenPhase>) -> bool {
    matches!(
        phase,
        Some(PresentedOpenPhase::Opening | PresentedOpenPhase::Revealing)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_uri_component_matches_javascript() {
        assert_eq!(encode_uri_component("plain"), "plain");
        assert_eq!(encode_uri_component("a b"), "a%20b");
        assert_eq!(encode_uri_component("!~*'()-_."), "!~*'()-_.");
        assert_eq!(encode_uri_component("a+b"), "a%2Bb");
        assert_eq!(encode_uri_component("x/y?z"), "x%2Fy%3Fz");
        assert_eq!(encode_uri_component("caf\u{e9}"), "caf%C3%A9");
    }

    #[test]
    fn reveal_appends_action_before_anything_else() {
        assert_eq!(
            open_target_url(
                "api/present.open?sessionId=s&seq=1&index=0",
                PresentedAction::Reveal,
                None
            ),
            "api/present.open?sessionId=s&seq=1&index=0&action=reveal"
        );
        // An application choice is ignored for reveal, exactly like the oracle's branch order.
        assert_eq!(
            open_target_url("u", PresentedAction::Reveal, Some("app")),
            "u&action=reveal"
        );
    }

    #[test]
    fn application_uses_component_encoding() {
        assert_eq!(
            open_target_url("u", PresentedAction::Open, Some("My App")),
            "u&application=My%20App"
        );
        assert_eq!(open_target_url("u", PresentedAction::Open, None), "u");
    }

    #[test]
    fn pending_covers_opening_and_revealing_only() {
        assert!(is_pending(Some(PresentedOpenPhase::Opening)));
        assert!(is_pending(Some(PresentedOpenPhase::Revealing)));
        assert!(!is_pending(Some(PresentedOpenPhase::Error)));
        assert!(!is_pending(Some(PresentedOpenPhase::RevealError)));
        assert!(!is_pending(Some(PresentedOpenPhase::NativeUnavailable)));
        assert!(!is_pending(None));
    }
}
