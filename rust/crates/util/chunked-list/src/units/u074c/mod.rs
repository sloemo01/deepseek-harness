//! Persistent append-only lists with bounded copying and JSON checkpoint
//! validation.

use std::sync::Arc;

use dsh_prelude::serde_json::Value as JsonValue;

pub const CHUNK_CAPACITY: usize = 64;

/// Newest chunk of an immutable list. Values within each chunk follow
/// insertion order. Operations share values and older chunks.
#[derive(Debug)]
pub struct ChunkedList<T> {
    /// Values in insertion order. Never empty in a valid node and never longer
    /// than [`CHUNK_CAPACITY`].
    pub values: Vec<T>,
    /// Older chunks, nearest first.
    pub previous: Option<Arc<ChunkedList<T>>>,
}

impl<T: Clone> Clone for ChunkedList<T> {
    fn clone(&self) -> Self {
        Self {
            values: self.values.clone(),
            previous: self.previous.clone(),
        }
    }
}

impl<T: Clone> Clone for ArcChunkedList<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// Shared handle used to preserve cheap persistent structure in Rust.
pub struct ArcChunkedList<T>(Arc<ChunkedList<T>>);

impl<T> ArcChunkedList<T> {
    pub fn node(&self) -> &Arc<ChunkedList<T>> {
        &self.0
    }
}

/// Append without modifying the input, copying at most one 64-value chunk.
pub fn append_chunked_list<T: Clone>(
    head: Option<&Arc<ChunkedList<T>>>,
    value: T,
) -> Arc<ChunkedList<T>> {
    match head {
        None => Arc::new(ChunkedList {
            values: vec![value],
            previous: None,
        }),
        Some(head) if head.values.len() == CHUNK_CAPACITY => Arc::new(ChunkedList {
            values: vec![value],
            previous: Some(Arc::clone(head)),
        }),
        Some(head) => {
            let mut values = head.values.clone();
            values.push(value);
            Arc::new(ChunkedList {
                values,
                previous: head.previous.clone(),
            })
        }
    }
}

/// Visit all values in insertion order, with O(N) time and O(N / 64) scratch
/// space.
pub fn iterate_chunked_list<'a, T>(
    head: Option<&'a Arc<ChunkedList<T>>>,
) -> impl Iterator<Item = &'a T> {
    let mut chunks = Vec::new();
    let mut current = head;
    while let Some(chunk) = current {
        chunks.push(chunk);
        current = chunk.previous.as_ref();
    }
    chunks.reverse();
    chunks.into_iter().flat_map(|chunk| chunk.values.iter())
}

/// Validation failures for checkpoint-shaped list data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkedListValidationError {
    NotObject,
    UnknownField(String),
    ValuesNotArray,
    EmptyChunk,
    OversizedChunk { len: usize },
    InvalidValue { index: usize, message: String },
    InvalidPrevious(String),
}

impl std::fmt::Display for ChunkedListValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotObject => f.write_str("chunked list checkpoint must be an object"),
            Self::UnknownField(field) => {
                write!(f, "chunked list checkpoint has unknown field {field}")
            }
            Self::ValuesNotArray => f.write_str("chunked list values must be an array"),
            Self::EmptyChunk => f.write_str("chunked list chunks must not be empty"),
            Self::OversizedChunk { len } => write!(
                f,
                "chunked list chunk length {len} exceeds {CHUNK_CAPACITY}"
            ),
            Self::InvalidValue { index, message } => {
                write!(f, "invalid chunked list value at {index}: {message}")
            }
            Self::InvalidPrevious(message) => write!(f, "invalid previous chunk: {message}"),
        }
    }
}

impl std::error::Error for ChunkedListValidationError {}

/// Validate and decode a strict recursive JSON checkpoint. `parse_value` is
/// caller-owned validation for each stored value and may itself reject.
pub fn chunked_list_from_json<T>(
    value: &JsonValue,
    parse_value: impl Fn(&JsonValue) -> Result<T, String>,
) -> Result<Arc<ChunkedList<T>>, ChunkedListValidationError> {
    fn decode<T>(
        value: &JsonValue,
        parse_value: &impl Fn(&JsonValue) -> Result<T, String>,
    ) -> Result<Arc<ChunkedList<T>>, ChunkedListValidationError> {
        let object = value
            .as_object()
            .ok_or(ChunkedListValidationError::NotObject)?;
        for key in object.keys() {
            if key != "values" && key != "previous" {
                return Err(ChunkedListValidationError::UnknownField(key.clone()));
            }
        }
        let values = object
            .get("values")
            .and_then(JsonValue::as_array)
            .ok_or(ChunkedListValidationError::ValuesNotArray)?;
        if values.is_empty() {
            return Err(ChunkedListValidationError::EmptyChunk);
        }
        if values.len() > CHUNK_CAPACITY {
            return Err(ChunkedListValidationError::OversizedChunk { len: values.len() });
        }
        let mut decoded = Vec::with_capacity(values.len());
        for (index, item) in values.iter().enumerate() {
            decoded.push(
                parse_value(item).map_err(|message| ChunkedListValidationError::InvalidValue {
                    index,
                    message,
                })?,
            );
        }
        let previous =
            match object.get("previous") {
                None | Some(JsonValue::Null) => None,
                Some(previous) => Some(decode(previous, parse_value).map_err(|error| {
                    ChunkedListValidationError::InvalidPrevious(error.to_string())
                })?),
            };
        Ok(Arc::new(ChunkedList {
            values: decoded,
            previous,
        }))
    }
    decode(value, &parse_value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn append_shares_full_head_and_iterates_in_order() {
        let mut head = None;
        for value in 0..65 {
            head = Some(append_chunked_list(head.as_ref(), value));
        }
        let head = head.unwrap();
        assert_eq!(head.values, vec![64]);
        let values: Vec<_> = iterate_chunked_list(Some(&head)).copied().collect();
        assert_eq!(values, (0..65).collect::<Vec<_>>());
    }

    #[test]
    fn json_checkpoint_rejects_bad_shape_and_decodes_recursive_lists() {
        let raw = json!({"values":[1,2],"previous":{"values":[0]}});
        let list = chunked_list_from_json(&raw, |value| {
            value.as_i64().ok_or_else(|| "expected integer".to_string())
        })
        .unwrap();
        let values: Vec<_> = iterate_chunked_list(Some(&list)).copied().collect();
        assert_eq!(values, vec![0, 1, 2]);
        assert!(
            chunked_list_from_json(&json!({"values":[],"extra":true}), |_| Ok::<_, String>(()))
                .is_err()
        );
    }
}
