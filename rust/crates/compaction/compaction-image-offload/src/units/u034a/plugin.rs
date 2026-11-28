//! Image offload executor recovery wiring for the compaction seam.
//!
//! Port of `packages/compaction/compaction-image-offload/src/index.ts`.
//!
//! Cross-lane facade: the TypeScript plugin listens on the cordis waterfalls
//! `agent/request-error` (yielding `RequestErrorAction`) and
//! `compaction/summary-error` (yielding `boolean`), owned by the agent-loop
//! and compaction lanes; the waterfall composition remains outside this crate.
//! The canonical session projection itself is implemented by
//! [`super::projection::ImageOffloadMessageProjection`]. The decision logic below is the
//! exact listener body in both cases, so the wiring pass only has to adapt
//! the inputs and map [`RequestErrorRecovery`] / [`SummaryRecovery`] onto the
//! waterfall outcomes (`Delegate` = `next()`, `Retry` = `{ kind: 'retry' }`,
//! `Handled` = `true`, `Aborted` = the thrown cancellation). Plugin metadata
//! matches: name `compaction-image-offload`, inject `['agents', 'sessions']`.

use dsh_core::ids::SessionSeq;

use dsh_llm_llm::units::u085a::{IMAGE_OFFLOAD_REQUIRED_CODE, LlmError, LlmFailure};

use super::image_offload::{ImageOffloadSession, offload_oldest_images};

/// Function-plugin name from the TypeScript export.
pub const PLUGIN_NAME: &str = "compaction-image-offload";

/// Function-plugin service injections from the TypeScript export.
pub const PLUGIN_INJECT: &[&str] = &["agents", "sessions"];

/// Outcome of the `agent/request-error` listener body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestErrorRecovery {
    /// Not applicable or nothing left to offload: delegate with `next()`.
    Delegate,
    /// A durable selection was recorded; retry without spending retry budget
    /// (`{ kind: 'retry' }`, no `llm/retry` event).
    Retry,
}

/// The `agent/request-error` listener body. A durable surface repair, not a
/// provider retry: it spends no retry budget and logs no retry event.
///
/// `surface_nodes` are the session surface nodes in model-request order (the
/// TypeScript listener reads `agent.session.surface.nodes`). `aborted` is the
/// request signal state at dispatch.
pub fn recover_request_error<S: ImageOffloadSession + ?Sized>(
    session: &mut S,
    surface_nodes: &[SessionSeq],
    failure: &LlmFailure,
    aborted: bool,
) -> RequestErrorRecovery {
    if failure.code != IMAGE_OFFLOAD_REQUIRED_CODE || failure.offload_images.is_none() || aborted {
        return RequestErrorRecovery::Delegate;
    }
    let count = failure.offload_images.unwrap_or(0);
    if !offload_oldest_images(session, surface_nodes, count) {
        return RequestErrorRecovery::Delegate;
    }
    RequestErrorRecovery::Retry
}

/// Outcome of the `compaction/summary-error` listener body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummaryRecovery {
    /// Not applicable or nothing left to offload: delegate with `next()`.
    Delegate,
    /// A durable selection was recorded; the summary waterfall resolves `true`
    /// and the compaction backend re-derives, re-prices, and retries.
    Handled,
    /// The signal was already aborted when a matching error arrived: the
    /// TypeScript listener's `throwIfAborted` rejects the waterfall without
    /// recording anything.
    Aborted,
}

/// The `compaction/summary-error` listener body.
///
/// `source_event_seqs` is the summary region in the failed request's order.
/// `aborted` is the summary signal state at dispatch. The TypeScript
/// `error instanceof LlmError` check is unnecessary at this typed boundary:
/// callers composing a heterogeneous error channel must delegate non-LLM
/// errors before invoking this function, exactly as the waterfall listener
/// does.
pub fn recover_summary_error<S: ImageOffloadSession + ?Sized>(
    session: &mut S,
    source_event_seqs: &[SessionSeq],
    error: &LlmError,
    aborted: bool,
) -> SummaryRecovery {
    if error.failure.code != IMAGE_OFFLOAD_REQUIRED_CODE || error.failure.offload_images.is_none() {
        return SummaryRecovery::Delegate;
    }
    if aborted {
        return SummaryRecovery::Aborted;
    }
    let count = error.failure.offload_images.unwrap_or(0);
    if !offload_oldest_images(session, source_event_seqs, count) {
        return SummaryRecovery::Delegate;
    }
    SummaryRecovery::Handled
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use dsh_llm_llm::units::u085a::{
        ContentBlock, ImageAttachmentRef, Message, MessageSource, create_user_message,
    };

    use super::super::projection::ImageOffloadTarget;

    struct FakeSession {
        events: HashMap<u64, (String, Message)>,
        appended: usize,
    }

    impl ImageOffloadSession for FakeSession {
        fn event_type_at(&self, seq: SessionSeq) -> Option<String> {
            self.events.get(&seq.get()).map(|entry| entry.0.clone())
        }

        fn derive_event_message_at(&self, seq: SessionSeq) -> Option<Message> {
            self.events.get(&seq.get()).map(|entry| entry.1.clone())
        }

        fn append_image_offload(&mut self, _targets: Vec<ImageOffloadTarget>) {
            self.appended += 1;
        }
    }

    fn image() -> ContentBlock {
        ContentBlock::Image {
            attachment: ImageAttachmentRef {
                attachment_id: dsh_llm_llm::units::u085a::AttachmentId::new(format!(
                    "sha256:{}",
                    "a".repeat(64)
                ))
                .unwrap(),
                width: 1,
                height: 1,
                bytes: 1,
                media_type: dsh_llm_llm::units::u085a::ImageMediaType::Png,
                name: None,
                original_dimensions: None,
            },
            offloaded: None,
        }
    }

    fn session_with_image() -> FakeSession {
        let message = create_user_message(vec![image()], MessageSource::User);
        FakeSession {
            events: HashMap::from([(0, ("user/message".into(), message))]),
            appended: 0,
        }
    }

    fn failure(code: &str, offload_images: Option<u64>) -> LlmFailure {
        let mut failure = LlmFailure::new("request images exceed the route budget", code);
        failure.offload_images = offload_images;
        failure
    }

    fn seqs(values: &[u64]) -> Vec<SessionSeq> {
        values
            .iter()
            .map(|value| SessionSeq::try_from(*value).unwrap())
            .collect()
    }

    #[test]
    fn request_error_recovers_matching_failures_and_delegates_the_rest() {
        let nodes = seqs(&[0]);
        // Matching failure records a decision and retries.
        let mut session = session_with_image();
        let outcome = recover_request_error(
            &mut session,
            &nodes,
            &failure(IMAGE_OFFLOAD_REQUIRED_CODE, Some(1)),
            false,
        );
        assert_eq!(outcome, RequestErrorRecovery::Retry);
        assert_eq!(session.appended, 1);

        // Wrong code delegates even with a count.
        let mut session = session_with_image();
        let outcome =
            recover_request_error(&mut session, &nodes, &failure("SERVER", Some(1)), false);
        assert_eq!(outcome, RequestErrorRecovery::Delegate);
        assert_eq!(session.appended, 0);

        // Missing count delegates.
        let mut session = session_with_image();
        let outcome = recover_request_error(
            &mut session,
            &nodes,
            &failure(IMAGE_OFFLOAD_REQUIRED_CODE, None),
            false,
        );
        assert_eq!(outcome, RequestErrorRecovery::Delegate);
        assert_eq!(session.appended, 0);

        // An aborted signal delegates without recording.
        let mut session = session_with_image();
        let outcome = recover_request_error(
            &mut session,
            &nodes,
            &failure(IMAGE_OFFLOAD_REQUIRED_CODE, Some(1)),
            true,
        );
        assert_eq!(outcome, RequestErrorRecovery::Delegate);
        assert_eq!(session.appended, 0);

        // Nothing left to offload delegates.
        let mut session = FakeSession {
            events: HashMap::new(),
            appended: 0,
        };
        let outcome = recover_request_error(
            &mut session,
            &nodes,
            &failure(IMAGE_OFFLOAD_REQUIRED_CODE, Some(1)),
            false,
        );
        assert_eq!(outcome, RequestErrorRecovery::Delegate);
    }

    #[test]
    fn summary_error_orders_delegation_before_cancellation() {
        let nodes = seqs(&[0]);
        let error = LlmError::with_failure(failure(IMAGE_OFFLOAD_REQUIRED_CODE, Some(1)));
        // Matching error records and handles.
        let mut session = session_with_image();
        assert_eq!(
            recover_summary_error(&mut session, &nodes, &error, false),
            SummaryRecovery::Handled
        );
        assert_eq!(session.appended, 1);

        // Cancellation of a matching error aborts without recording.
        let mut session = session_with_image();
        assert_eq!(
            recover_summary_error(&mut session, &nodes, &error, true),
            SummaryRecovery::Aborted
        );
        assert_eq!(session.appended, 0);

        // Non-matching errors delegate even when aborted: the instance check
        // precedes throwIfAborted in the TypeScript listener.
        let other = LlmError::new("no count", IMAGE_OFFLOAD_REQUIRED_CODE);
        let mut session = session_with_image();
        assert_eq!(
            recover_summary_error(&mut session, &nodes, &other, true),
            SummaryRecovery::Delegate
        );
        let wrong_code = LlmError::with_failure(failure("SERVER", Some(1)));
        assert_eq!(
            recover_summary_error(&mut session, &nodes, &wrong_code, false),
            SummaryRecovery::Delegate
        );

        // Nothing left to offload delegates.
        let mut empty = FakeSession {
            events: HashMap::new(),
            appended: 0,
        };
        assert_eq!(
            recover_summary_error(&mut empty, &nodes, &error, false),
            SummaryRecovery::Delegate
        );
    }
}
