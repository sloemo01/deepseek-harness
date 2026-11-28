//! Program images for tool values that reference finalized result images.

use std::collections::{HashMap, HashSet};

use dsh_prelude::serde_json::Value;

/// One image attachment reference in finalized result content.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageAttachmentRef {
    pub attachment_id: String,
    pub value: Value,
}

fn map_image_entries(value: &Value, replace: &mut dyn FnMut(&str) -> Option<Value>) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| map_image_entries(item, replace))
                .collect(),
        ),
        Value::Object(object) => {
            if object.get("type").and_then(Value::as_str) == Some("image")
                && let Some(attachment_id) = object
                    .get("attachment")
                    .and_then(|a| a.get("attachmentId"))
                    .and_then(Value::as_str)
                && let Some(replaced) = replace(attachment_id)
            {
                return replaced;
            }
            Value::Object(
                object
                    .iter()
                    .map(|(key, item)| (key.clone(), map_image_entries(item, replace)))
                    .collect(),
            )
        }
        _ => value.clone(),
    }
}

/// Replace each image entry whose attachment is one of the finalized result
/// images. Entries naming another attachment stay JSON. Returns `None` unless
/// every finalized image was readable and substituted.
pub fn substitute_program_images(
    value: &Value,
    images: &[ImageAttachmentRef],
    mut image: impl FnMut(&ImageAttachmentRef) -> Option<Value>,
) -> Option<Value> {
    let refs: HashMap<String, &ImageAttachmentRef> = images
        .iter()
        .map(|reference| (reference.attachment_id.clone(), reference))
        .collect();
    let mut substituted = HashSet::new();
    let mut unreadable = HashSet::new();
    let result = map_image_entries(value, &mut |attachment_id| {
        let Some(reference) = refs.get(attachment_id) else {
            return None;
        };
        let program_image = image(reference);
        if program_image.is_some() {
            substituted.insert(attachment_id.to_owned());
        } else {
            unreadable.insert(attachment_id.to_owned());
        }
        program_image
    });
    if unreadable.is_empty() && substituted.len() == refs.len() {
        Some(result)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn substitutes_only_when_every_final_image_is_used_and_readable() {
        let input =
            json!({ "items": [{ "type": "image", "attachment": { "attachmentId": "a1" } }] });
        let refs = vec![ImageAttachmentRef {
            attachment_id: "a1".into(),
            value: json!({ "path": "/tmp/a.png" }),
        }];
        let out = substitute_program_images(&input, &refs, |reference| {
            Some(json!({ "image": reference.value["path"] }))
        })
        .unwrap();
        assert_eq!(out["items"][0]["image"], "/tmp/a.png");

        assert!(
            substitute_program_images(&input, &refs, |_| None).is_none(),
            "unreadable finalized image rejects the whole value"
        );
    }
}
