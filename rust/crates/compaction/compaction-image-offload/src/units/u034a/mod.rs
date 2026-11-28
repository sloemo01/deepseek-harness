//! Image offload compaction pass: replaces inline base64 images in older turns with
//! compact reference placeholders while keeping recent images inline.
//!
//! Ported from `packages/compaction/compaction-image-offload/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ImageOffloadConfig {
    pub keep_recent_images: usize,
}

impl Default for ImageOffloadConfig {
    fn default() -> Self {
        Self {
            keep_recent_images: 2,
        }
    }
}

fn is_image_part(part: &Value) -> bool {
    matches!(
        part.get("type").and_then(Value::as_str),
        Some("image" | "image_url")
    )
}

/// Offload older image parts from multipart message arrays, returning `(updated, offloaded_count)`.
pub fn offload_historical_images(
    messages: &[Value],
    cfg: &ImageOffloadConfig,
) -> (Vec<Value>, usize) {
    let mut coords = Vec::new();
    for (mi, msg) in messages.iter().enumerate() {
        if let Some(parts) = msg.get("content").and_then(Value::as_array) {
            for (pi, part) in parts.iter().enumerate() {
                if is_image_part(part) {
                    coords.push((mi, pi));
                }
            }
        }
    }
    let offload_count = coords.len().saturating_sub(cfg.keep_recent_images);
    let mut out = messages.to_vec();
    for &(mi, pi) in &coords[..offload_count] {
        if let Some(parts) = out[mi].get_mut("content").and_then(Value::as_array_mut) {
            parts[pi] = json!({
                "type": "text",
                "text": "[image offloaded from earlier turn]"
            });
        }
    }
    (out, offload_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offloads_older_images_and_keeps_recent() {
        let msgs = vec![
            json!({ "role": "user", "content": [{ "type": "image", "data": "aaa" }] }),
            json!({ "role": "user", "content": [{ "type": "image", "data": "bbb" }] }),
        ];
        let (res, n) = offload_historical_images(
            &msgs,
            &ImageOffloadConfig {
                keep_recent_images: 1,
            },
        );
        assert_eq!(n, 1);
        assert_eq!(res[0]["content"][0]["type"], "text");
        assert_eq!(res[1]["content"][0]["type"], "image");
    }
}
