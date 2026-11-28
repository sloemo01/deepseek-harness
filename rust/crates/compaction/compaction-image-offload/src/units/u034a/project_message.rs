//! Immutable application of the image occurrences recorded by `image/offload`.
//!
//! Port of `packages/compaction/compaction-image-offload/src/project-message.ts`.
//! Rust values are immutable by default, so the TypeScript `deepFreeze` commit
//! point is inherent in returning a new `Message`.

use dsh_llm_llm::units::u085a::{ContentBlock, Message};

use super::projection::ImageOffloadError;

/// Project selected image occurrences to immutable offloaded blocks.
///
/// `indexes` are nonempty, strictly increasing depth-first image indexes over
/// the message content; every occurrence counts, including already offloaded
/// ones. Returns a message with the same identity and the selected images
/// marked. Unselected blocks keep their original value identity.
///
/// # Errors
///
/// - `image/offload: image index {i} is already offloaded` when a selected
///   occurrence was already offloaded; iteration order surfaces this before
///   the completeness check.
/// - `image/offload: image index {i} does not exist` when a selected
///   occurrence is missing.
pub fn offload_message_images(
    message: &Message,
    indexes: &[u64],
) -> Result<Message, ImageOffloadError> {
    let mut image_index: u64 = 0;
    let mut selected: usize = 0;
    let mut content: Vec<ContentBlock> = Vec::with_capacity(message.content().len());
    for block in message.content() {
        let mut projected = block.clone();
        if let ContentBlock::Image { offloaded, .. } = block {
            if image_index == indexes.get(selected).copied().unwrap_or(u64::MAX) {
                if *offloaded == Some(true) {
                    return Err(ImageOffloadError::new(format!(
                        "image/offload: image index {image_index} is already offloaded"
                    )));
                }
                projected = block.clone_with_offloaded();
                selected += 1;
            }
            image_index += 1;
        }
        content.push(projected);
    }
    if selected != indexes.len() {
        return Err(ImageOffloadError::new(format!(
            "image/offload: image index {} does not exist",
            indexes[selected]
        )));
    }
    Ok(message.with_content(content))
}

impl CloneWithOffloaded for ContentBlock {
    fn clone_with_offloaded(&self) -> Self {
        match self {
            ContentBlock::Image {
                attachment,
                offloaded: _,
            } => ContentBlock::Image {
                attachment: attachment.clone(),
                offloaded: Some(true),
            },
            other => other.clone(),
        }
    }
}

/// Private helper so the projection clone stays local to this module.
trait CloneWithOffloaded {
    fn clone_with_offloaded(&self) -> Self;
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{ImageAttachmentRef, create_user_message};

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

    fn marked(message: &Message) -> Vec<bool> {
        message
            .content()
            .iter()
            .map(|block| match block {
                ContentBlock::Image { offloaded, .. } => *offloaded == Some(true),
                _ => false,
            })
            .collect()
    }

    #[test]
    fn marks_selected_occurrences_and_preserves_identity_and_unselected_blocks() {
        let message = create_user_message(
            vec![
                ContentBlock::Text {
                    text: "before".into(),
                },
                image(),
                image(),
                ContentBlock::Text {
                    text: "after".into(),
                },
            ],
            dsh_llm_llm::units::u085a::MessageSource::User,
        );
        let projected = offload_message_images(&message, &[1]).unwrap();
        assert_eq!(projected.id(), message.id());
        assert_eq!(marked(&projected), vec![false, false, true, false]);
        // Unselected blocks keep their exact values, including offloaded: None.
        assert_eq!(projected.content()[0], message.content()[0]);
        assert_eq!(projected.content()[1], message.content()[1]);
        assert_eq!(projected.content()[3], message.content()[3]);
        // The source message is untouched.
        assert_eq!(marked(&message), vec![false, false, false, false]);
        // A second decision accumulates on the projected message.
        let again = offload_message_images(&projected, &[0]).unwrap();
        assert_eq!(marked(&again), vec![false, true, true, false]);
    }

    #[test]
    fn rejects_already_offloaded_and_missing_occurrences_in_order() {
        let message = create_user_message(
            vec![image()],
            dsh_llm_llm::units::u085a::MessageSource::User,
        );
        let projected = offload_message_images(&message, &[0]).unwrap();
        let error = offload_message_images(&projected, &[0]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "image/offload: image index 0 is already offloaded"
        );
        let error = offload_message_images(&message, &[2]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "image/offload: image index 2 does not exist"
        );
        // Iteration-order errors win over the trailing completeness check.
        let error = offload_message_images(&projected, &[0, 4]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "image/offload: image index 0 is already offloaded"
        );
    }
}
