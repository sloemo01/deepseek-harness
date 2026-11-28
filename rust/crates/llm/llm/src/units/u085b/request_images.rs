//! Retained request-image references and per-occurrence transport budgets.

use std::collections::{HashMap, HashSet};

use dsh_attachment_attachment::units::u009a::types::{ImageAttachmentRef, RequestImageAttachment};

use super::message::RequestMessage;
use super::types::{ContentBlock, ImageBudgetRepresentation, LlmFailure, LlmImageRequestBudget};

pub const IMAGE_OFFLOAD_REQUIRED_CODE: &str = "IMAGE_OFFLOAD_REQUIRED";

/// Base64 length of raw image bytes, including padding.
pub fn base64_length(bytes: f64) -> f64 {
    (bytes / 3.0).ceil() * 4.0
}

/// Retained image occurrences in wire order, including repeated references.
pub fn retained_image_blocks(messages: &[RequestMessage]) -> Vec<&ImageAttachmentRef> {
    let mut out = Vec::new();
    for message in messages {
        for block in message.content() {
            if let ContentBlock::Image {
                attachment,
                offloaded,
                ..
            } = block
            {
                if *offloaded != Some(true) {
                    out.push(attachment);
                }
            }
        }
    }
    out
}

/// Collect one reference per retained attachment for request encoding,
/// keeping the first reference for each attachment id in message order.
pub fn unique_request_image_refs(messages: &[RequestMessage]) -> Vec<ImageAttachmentRef> {
    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for attachment in retained_image_blocks(messages) {
        if seen.insert(attachment.attachment_id.clone()) {
            refs.push(attachment.clone());
        }
    }
    refs
}

/// Number of oldest retained image occurrences one route budget removes, in
/// whole count and byte quanta, once the budget is exceeded.
pub fn offloaded_image_prefix_count(
    lengths: &[f64],
    max_images: Option<f64>,
    max_bytes: Option<f64>,
    count_quantum: Option<f64>,
    byte_quantum: Option<f64>,
) -> f64 {
    fn js_max_zero(value: f64) -> f64 {
        if value.is_nan() {
            f64::NAN
        } else {
            value.max(0.0)
        }
    }

    let total: f64 = lengths.iter().sum();
    let excess_count = max_images.map_or(0.0, |max| js_max_zero(lengths.len() as f64 - max));
    let excess_bytes = max_bytes.map_or(0.0, |max| js_max_zero(total - max));
    if excess_count == 0.0 && excess_bytes == 0.0 {
        return 0.0;
    }
    let count_quantum = count_quantum.unwrap_or(1.0);
    let byte_quantum = byte_quantum.unwrap_or(1.0);
    let remove_count = if excess_count == 0.0 {
        0.0
    } else {
        (excess_count / count_quantum).ceil() * count_quantum
    };
    let remove_bytes = if excess_bytes == 0.0 {
        0.0
    } else {
        (excess_bytes / byte_quantum).ceil() * byte_quantum
    };
    let mut count = 0.0;
    let mut removed_bytes = 0.0;
    for image_bytes in lengths {
        let byte_target_met = remove_bytes == 0.0
            || if byte_quantum == 1.0 {
                removed_bytes >= remove_bytes
            } else {
                removed_bytes > remove_bytes
            };
        if count >= remove_count && byte_target_met {
            break;
        }
        removed_bytes += image_bytes;
        count += 1.0;
    }
    count
}

/// Number of oldest retained occurrences a route must still offload before a
/// derived request fits its exact representation budget; zero when it fits.
pub fn required_image_offload(
    messages: &[RequestMessage],
    budget: &LlmImageRequestBudget,
    mut version_bytes: impl FnMut(&ImageAttachmentRef) -> f64,
) -> f64 {
    let lengths: Vec<f64> = retained_image_blocks(messages)
        .into_iter()
        .map(|attachment| {
            let bytes = version_bytes(attachment);
            if budget.representation == ImageBudgetRepresentation::Base64 {
                base64_length(bytes)
            } else {
                bytes
            }
        })
        .collect();
    offloaded_image_prefix_count(
        &lengths,
        budget.max_images,
        budget.max_bytes,
        budget.count_quantum,
        budget.byte_quantum,
    )
}

/// Check every retained occurrence against the budget of the selected wire representation.
pub fn request_image_budget_failure(
    messages: &[RequestMessage],
    versions: &HashMap<String, RequestImageAttachment>,
    budget: &LlmImageRequestBudget,
    overflow_message: &str,
) -> Option<LlmFailure> {
    let offload_images = required_image_offload(messages, budget, |attachment| {
        versions
            .get(attachment.attachment_id.as_str())
            .unwrap_or_else(|| {
                panic!(
                    "missing encoded request image version for attachment {}",
                    attachment.attachment_id
                )
            })
            .bytes as f64
    });
    if offload_images == 0.0 {
        return None;
    }
    let mut failure = LlmFailure::new(
        format!(
            "{overflow_message}; {offload_images} more oldest occurrence(s) must be offloaded."
        ),
        IMAGE_OFFLOAD_REQUIRED_CODE,
    );
    failure.offload_images = Some(offload_images);
    Some(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u085b::message::MessageSource;
    use dsh_attachment_attachment::units::u009a::types::{
        AttachmentId, ImageMediaType, ImageVariantId, RequestImageDepth, RequestImageSpace,
    };
    use dsh_prelude::bytes::Bytes;

    fn image(id: &str, bytes: u64) -> ImageAttachmentRef {
        ImageAttachmentRef {
            attachment_id: AttachmentId::new(id).unwrap(),
            media_type: ImageMediaType::Png,
            bytes,
            width: 1,
            height: 1,
            name: None,
            original_dimensions: None,
        }
    }

    fn messages(ids: &[&str]) -> Vec<RequestMessage> {
        ids.iter()
            .map(|id| {
                RequestMessage::Message(crate::units::u085b::message::create_user_message(
                    vec![ContentBlock::Image {
                        attachment: image(id, 10),
                        offloaded: None,
                        extra: Default::default(),
                    }],
                    MessageSource::user(),
                ))
            })
            .collect()
    }

    #[test]
    fn unique_refs_keep_first_occurrence_order() {
        let refs = unique_request_image_refs(&messages(&["a", "b", "a", "c"]));
        let ids: Vec<_> = refs
            .iter()
            .map(|image| image.attachment_id.as_str().to_owned())
            .collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn offload_prefix_uses_whole_quanta() {
        assert_eq!(
            offloaded_image_prefix_count(&[10.0, 10.0, 10.0], Some(2.0), None, Some(2.0), None),
            2.0
        );
        assert_eq!(
            offloaded_image_prefix_count(&[10.0, 10.0, 10.0], None, Some(15.0), None, Some(10.0)),
            3.0
        );
        assert_eq!(
            offloaded_image_prefix_count(&[10.0, 10.0, 10.0], None, Some(25.0), None, None),
            1.0
        );
        assert_eq!(
            offloaded_image_prefix_count(&[2.5, 2.5], None, Some(2.5), None, None),
            2.0
        );
        // JavaScript arithmetic makes a zero byte quantum produce NaN; the
        // byte target can never be met, so every occurrence is removed.
        assert_eq!(
            offloaded_image_prefix_count(&[1.0, 1.0], None, Some(1.0), None, Some(0.0)),
            2.0
        );
    }

    #[test]
    fn budget_failure_uses_base64_representation_and_exact_message() {
        let input = messages(&["a", "b"]);
        let mut versions = HashMap::new();
        for id in ["a", "b"] {
            let reference = image(id, 3);
            versions.insert(
                id.to_owned(),
                RequestImageAttachment {
                    variant_id: ImageVariantId::new(format!("v-{id}")).unwrap(),
                    attachment: reference,
                    data: Bytes::from_static(b"abc"),
                    media_type: ImageMediaType::Png,
                    bytes: 3,
                    width: 1,
                    height: 1,
                    depth: RequestImageDepth::Uchar,
                    space: RequestImageSpace::Srgb,
                    has_alpha: false,
                },
            );
        }
        let budget = LlmImageRequestBudget {
            representation: ImageBudgetRepresentation::Base64,
            max_bytes: Some(4.0),
            max_images: None,
            byte_quantum: None,
            count_quantum: None,
        };
        let failure = request_image_budget_failure(&input, &versions, &budget, "too many bytes")
            .expect("two base64-encoded 4-byte images exceed one 4-byte budget");
        assert_eq!(failure.code, IMAGE_OFFLOAD_REQUIRED_CODE);
        assert_eq!(failure.offload_images, Some(1.0));
        assert_eq!(
            failure.message,
            "too many bytes; 1 more oldest occurrence(s) must be offloaded."
        );
    }
}
