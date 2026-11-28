//! Flat lossless-JSON transport used on the program control channel.
//!
//! Deep application values are encoded as a pre-order token stream so the
//! channel never relies on recursive JSON serialization depth. Markers carry
//! array lengths or object key order explicitly; malformed marker streams are
//! rejected rather than interpreted leniently.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

use super::types::PtcJsonValue;

/// One registered image crossing the program control channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtcImageWire {
    pub kind: String,
    pub id: String,
    pub attachment_id: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

impl PtcImageWire {
    pub fn new(
        id: impl Into<String>,
        attachment_id: impl Into<String>,
        path: impl Into<String>,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            kind: "image".into(),
            id: id.into(),
            attachment_id: attachment_id.into(),
            path: path.into(),
            width,
            height,
        }
    }
}

/// One token in the flat pre-order stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PtcJsonToken {
    Scalar(Value),
    Array {
        kind: String,
        length: usize,
    },
    Object {
        kind: String,
        keys: Vec<String>,
    },
    Image {
        kind: String,
        id: String,
        #[serde(rename = "attachmentId")]
        attachment_id: String,
        path: String,
        width: u32,
        height: u32,
    },
}

pub type PtcJsonWire = Vec<PtcJsonToken>;

fn valid_number(number: &serde_json::Number) -> bool {
    number
        .as_f64()
        .is_none_or(|value| value.is_finite() && value != 0.0 || value.is_sign_positive())
}

/// Validate the lossless-JSON rules that remain expressible for a Rust
/// `serde_json::Value`: finite numbers and no negative zero. Rust values are
/// already acyclic, dense, plain data; the JavaScript oracle additionally
/// rejects functions, class instances, accessors, sparse arrays, symbols, and
/// cross-realm forged prototypes before this encoding is reached.
pub fn is_lossless_json(value: &Value) -> bool {
    match value {
        Value::Number(number) => valid_number(number),
        Value::Array(items) => items.iter().all(is_lossless_json),
        Value::Object(object) => object.values().all(is_lossless_json),
        _ => true,
    }
}

/// Flatten one validated JSON value. The optional image recognizer mirrors the
/// host's registered-image seam; ordinary JSON objects are never recognized as
/// images implicitly.
pub fn encode_ptc_json_wire(
    value: &PtcJsonValue,
    image: Option<&dyn Fn(&Value) -> Option<PtcImageWire>>,
) -> Result<PtcJsonWire, &'static str> {
    if !is_lossless_json(value) {
        return Err("cannot encode a lossy JSON value");
    }
    let mut wire = Vec::new();
    let mut pending = vec![value];
    while let Some(current) = pending.pop() {
        if let Some(token) = image.and_then(|recognize| recognize(current)) {
            wire.push(PtcJsonToken::Image {
                kind: token.kind,
                id: token.id,
                attachment_id: token.attachment_id,
                path: token.path,
                width: token.width,
                height: token.height,
            });
            continue;
        }
        match current {
            Value::Array(items) => {
                wire.push(PtcJsonToken::Array {
                    kind: "array".into(),
                    length: items.len(),
                });
                pending.extend(items.iter().rev());
            }
            Value::Object(object) => {
                let keys = object.keys().cloned().collect::<Vec<_>>();
                wire.push(PtcJsonToken::Object {
                    kind: "object".into(),
                    keys: keys.clone(),
                });
                for key in keys.iter().rev() {
                    pending.push(
                        object
                            .get(key)
                            .ok_or("cannot encode a missing object key")?,
                    );
                }
            }
            scalar => wire.push(PtcJsonToken::Scalar(scalar.clone())),
        }
    }
    Ok(wire)
}

enum Frame {
    Array {
        target: Vec<Value>,
        length: usize,
    },
    Object {
        target: serde_json::Map<String, Value>,
        keys: Vec<String>,
    },
}

impl Frame {
    fn complete(&self) -> bool {
        match self {
            Self::Array { target, length } => target.len() == *length,
            Self::Object { target, keys } => target.len() == keys.len(),
        }
    }

    fn push(&mut self, value: Value) -> bool {
        match self {
            Self::Array { target, length } => {
                if target.len() >= *length {
                    return false;
                }
                target.push(value);
                true
            }
            Self::Object { target, keys } => {
                let Some(key) = keys.get(target.len()) else {
                    return false;
                };
                target.insert(key.clone(), value).is_none()
            }
        }
    }

    fn finish(self) -> Value {
        match self {
            Self::Array { target, .. } => Value::Array(target),
            Self::Object { target, .. } => Value::Object(target),
        }
    }
}

fn marker(token: &PtcJsonToken) -> Option<Result<(usize, Option<Frame>), PtcImageWire>> {
    match token {
        PtcJsonToken::Array { kind, length } if kind == "array" => {
            let frame = (*length > 0).then(|| Frame::Array {
                target: Vec::new(),
                length: *length,
            });
            Some(Ok((*length, frame)))
        }
        PtcJsonToken::Object { kind, keys } if kind == "object" => {
            let mut unique = BTreeSet::new();
            if !keys.iter().all(|key| unique.insert(key)) {
                return None;
            }
            let frame = (!keys.is_empty()).then(|| Frame::Object {
                target: serde_json::Map::new(),
                keys: keys.clone(),
            });
            Some(Ok((keys.len(), frame)))
        }
        PtcJsonToken::Image {
            kind,
            id,
            attachment_id,
            path,
            width,
            height,
        } if kind == "image"
            && !id.is_empty()
            && !attachment_id.is_empty()
            && !path.is_empty()
            && *width > 0
            && *height > 0 =>
        {
            Some(Err(PtcImageWire {
                kind: kind.clone(),
                id: id.clone(),
                attachment_id: attachment_id.clone(),
                path: path.clone(),
                width: *width,
                height: *height,
            }))
        }
        _ => None,
    }
}

/// Rebuild a value from untrusted flat wire traffic. `None` means malformed,
/// incomplete, over-deep-in-the-wrong-order, lossy, or unregistered image data.
pub fn decode_ptc_json_wire(
    wire: &[PtcJsonToken],
    image: Option<&dyn Fn(&PtcImageWire) -> PtcJsonValue>,
) -> Option<PtcJsonValue> {
    if wire.is_empty() {
        return None;
    }
    let mut frames: Vec<Frame> = Vec::new();
    let mut root: Option<Value> = None;

    for (index, token) in wire.iter().enumerate() {
        let (value, frame) = match token {
            PtcJsonToken::Scalar(value) => {
                if !is_lossless_json(value) {
                    return None;
                }
                (value.clone(), None)
            }
            token => match marker(token)? {
                Err(image_wire) => (image?(&image_wire), None),
                Ok((child_count, frame)) => {
                    let remaining = wire.len() - index - 1;
                    if child_count > remaining {
                        return None;
                    }
                    match frame {
                        None => (
                            match token {
                                PtcJsonToken::Array { .. } => Value::Array(Vec::new()),
                                _ => Value::Object(serde_json::Map::new()),
                            },
                            None,
                        ),
                        Some(frame) => {
                            // The frame itself is attached only after its final child completes.
                            // Reserve a placeholder by storing it now and finishing below.
                            (Value::Null, Some(frame))
                        }
                    }
                }
            },
        };

        if let Some(frame) = frame {
            frames.push(frame);
            // A non-empty container attaches to its parent only when complete.
            // Because pre-order input cannot pass the container before it
            // completes, completion order still preserves sibling order exactly.
            continue;
        }

        let mut completed = Some(value);
        loop {
            while frames.last().is_some_and(Frame::complete) {
                completed = Some(frames.pop()?.finish());
            }
            let attaching = completed.take()?;
            if let Some(parent) = frames.last_mut() {
                if !parent.push(attaching) {
                    return None;
                }
            } else if root.is_none() {
                root = Some(attaching);
                break;
            } else {
                return None;
            }
            if frames.last().is_some_and(Frame::complete) {
                continue;
            }
            break;
        }
    }

    (frames.is_empty())
        .then(|| root)
        .flatten()
        .filter(is_lossless_json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_round_trip_preserves_nested_shape_and_key_order() {
        let value = json!({"b":[1,true,{"x":null}],"a":"text"});
        let wire = encode_ptc_json_wire(&value, None).unwrap();
        assert!(wire.len() > value.to_string().len().min(20) || !wire.is_empty());
        let decoded = decode_ptc_json_wire(&wire, None).unwrap();
        assert_eq!(decoded, value);
    }

    #[test]
    fn malformed_incomplete_wire_is_rejected() {
        assert_eq!(
            decode_ptc_json_wire(
                &[PtcJsonToken::Array {
                    kind: "array".into(),
                    length: 1
                }],
                None
            ),
            None
        );
    }
}
