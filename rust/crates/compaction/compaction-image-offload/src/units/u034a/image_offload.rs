//! Select and log permanent image omissions in current model-request order.
//!
//! Port of `packages/compaction/compaction-image-offload/src/image-offload.ts`.

use dsh_core::ids::SessionSeq;

use dsh_llm_llm::units::u085a::{ContentBlock, Message};

use super::projection::ImageOffloadTarget;

/// Cross-lane facade over the live `Session` surface owned by
/// `@deepseek-ai/dsh-session`, whose Rust port (`dsh-core-session`) is not yet
/// implemented. The three methods mirror exactly the surface this unit reads:
/// event types at surface positions, live projected message derivation, and
/// the durable append commit point. When the session lane lands, its `Session`
/// type implements this trait and the recovery wiring in `plugin.rs` composes
/// unchanged.
pub trait ImageOffloadSession {
    /// Type of the durable event at `seq` (`user/message`, `tool/result`, …),
    /// or `None` when the position is not committed.
    fn event_type_at(&self, seq: SessionSeq) -> Option<String>;

    /// Live projected message derived from the event at `seq`, applying every
    /// committed projection; `None` when the event produces no message.
    fn derive_event_message_at(&self, seq: SessionSeq) -> Option<Message>;

    /// Append one `image/offload` decision event with the exact durable shape
    /// `{"targets":[...]}` produced by [`super::projection::image_offload_event_data`].
    /// The session owner validates the decision through
    /// [`super::projection::project_image_offload`] before committing, exactly
    /// as the TypeScript `Session.append` does.
    fn append_image_offload(&mut self, targets: Vec<ImageOffloadTarget>);
}

/// Record one decision omitting the oldest retained input-image occurrences.
///
/// Assistant nodes carry model output and are excluded. Image indexes count
/// every occurrence, including previously offloaded ones, within each message.
///
/// - `source_event_seqs`: input message events in the failed request's order.
/// - `count`: additional retained occurrences the adapter needs omitted.
///
/// Returns whether any occurrence remained to offload.
pub fn offload_oldest_images<S: ImageOffloadSession + ?Sized>(
    session: &mut S,
    source_event_seqs: &[SessionSeq],
    count: u64,
) -> bool {
    let mut remaining = count;
    let mut targets: Vec<ImageOffloadTarget> = Vec::new();
    for &seq in source_event_seqs {
        if remaining == 0 {
            break;
        }
        let kind = session.event_type_at(seq);
        if kind.as_deref() != Some("user/message") && kind.as_deref() != Some("tool/result") {
            continue;
        }
        let Some(message) = session.derive_event_message_at(seq) else {
            continue;
        };
        let mut image_indexes: Vec<u64> = Vec::new();
        let mut image_index: u64 = 0;
        for block in message.content() {
            if remaining == 0 {
                break;
            }
            if let ContentBlock::Image { offloaded, .. } = block {
                if *offloaded != Some(true) {
                    image_indexes.push(image_index);
                    remaining -= 1;
                }
                image_index += 1;
            }
        }
        if !image_indexes.is_empty() {
            targets.push(ImageOffloadTarget { seq, image_indexes });
        }
    }
    if targets.is_empty() {
        return false;
    }
    session.append_image_offload(targets);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use dsh_llm_llm::units::u085a::{ImageAttachmentRef, MessageSource, create_user_message};

    struct FakeSession {
        /// seq -> (event type, message)
        events: HashMap<u64, (String, Message)>,
        appended: Vec<Vec<ImageOffloadTarget>>,
    }

    impl FakeSession {
        fn with_user(seq: u64, images: usize) -> (u64, (String, Message)) {
            (
                seq,
                (
                    "user/message".into(),
                    create_user_message(vec![image(); images], MessageSource::User),
                ),
            )
        }
    }

    impl ImageOffloadSession for FakeSession {
        fn event_type_at(&self, seq: SessionSeq) -> Option<String> {
            self.events.get(&seq.get()).map(|entry| entry.0.clone())
        }

        fn derive_event_message_at(&self, seq: SessionSeq) -> Option<Message> {
            self.events.get(&seq.get()).map(|entry| entry.1.clone())
        }

        fn append_image_offload(&mut self, targets: Vec<ImageOffloadTarget>) {
            // Mirror the live session: apply the decision so later selections
            // observe the committed projection.
            for target in &targets {
                if let Some(entry) = self.events.get_mut(&target.seq.get()) {
                    let mut content = entry.1.content().to_vec();
                    let mut image_index = 0u64;
                    for block in content.iter_mut() {
                        if let ContentBlock::Image { offloaded, .. } = block {
                            if target.image_indexes.contains(&image_index) {
                                *offloaded = Some(true);
                            }
                            image_index += 1;
                        }
                    }
                    entry.1 = entry.1.with_content(content);
                }
            }
            self.appended.push(targets);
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

    fn seqs(values: &[u64]) -> Vec<SessionSeq> {
        values
            .iter()
            .map(|value| SessionSeq::try_from(*value).unwrap())
            .collect()
    }

    #[test]
    fn selects_oldest_retained_occurrences_in_request_order() {
        let mut session = FakeSession {
            events: HashMap::from([
                FakeSession::with_user(0, 2),
                FakeSession::with_user(1, 1),
                (
                    2,
                    (
                        "assistant/message".into(),
                        create_user_message(vec![image()], MessageSource::User),
                    ),
                ),
                (
                    3,
                    (
                        "turn/start".into(),
                        create_user_message(vec![], MessageSource::User),
                    ),
                ),
            ]),
            appended: Vec::new(),
        };
        assert!(offload_oldest_images(&mut session, &seqs(&[3, 0, 2, 1]), 2));
        assert_eq!(
            session.appended,
            vec![vec![ImageOffloadTarget {
                seq: SessionSeq::try_from(0).unwrap(),
                image_indexes: vec![0, 1],
            }]]
        );
        // Nothing remains to offload from those two images; the next decision
        // advances into the second message.
        assert!(offload_oldest_images(&mut session, &seqs(&[0, 1]), 1));
        assert_eq!(
            session.appended[1],
            vec![ImageOffloadTarget {
                seq: SessionSeq::try_from(1).unwrap(),
                image_indexes: vec![0],
            }]
        );
    }

    #[test]
    fn counts_offloaded_occurrences_in_indexes_but_skips_them() {
        let mut session = FakeSession {
            events: HashMap::from([FakeSession::with_user(0, 3)]),
            appended: Vec::new(),
        };
        assert!(offload_oldest_images(&mut session, &seqs(&[0]), 1));
        assert_eq!(session.appended[0][0].image_indexes, vec![0]);
        // The second decision counts the already offloaded first occurrence:
        // index 1 is the oldest retained image now.
        assert!(offload_oldest_images(&mut session, &seqs(&[0]), 1));
        assert_eq!(session.appended[1][0].image_indexes, vec![1]);
    }

    #[test]
    fn returns_false_when_nothing_remains_or_count_is_zero() {
        let mut session = FakeSession {
            events: HashMap::from([FakeSession::with_user(0, 1)]),
            appended: Vec::new(),
        };
        assert!(!offload_oldest_images(&mut session, &seqs(&[0]), 0));
        assert!(session.appended.is_empty());
        assert!(offload_oldest_images(&mut session, &seqs(&[0]), 1));
        assert!(!offload_oldest_images(&mut session, &seqs(&[0]), 1));
        assert_eq!(session.appended.len(), 1);
        // Missing positions and unknown seqs are skipped.
        assert!(!offload_oldest_images(&mut session, &seqs(&[9]), 1));
    }
}
