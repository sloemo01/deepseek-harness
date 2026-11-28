//! Rust port of `packages/util/chunked-list` (unit `u074c`).
//!
//! Persistent append-only lists with bounded copying and JSON checkpoint
//! validation. Values within each chunk follow insertion order. Callers treat
//! nodes, arrays, and stored values as immutable; operations share values and
//! older chunks. Sharing is expressed with `Arc` in Rust.

use std::sync::Arc;

use dsh_prelude::serde::{Deserialize, Serialize};

const CHUNK_CAPACITY: usize = 64;

/// Newest chunk of an immutable list; `None` represents the empty list.
///
/// The TypeScript original is a plain linked object chain. In Rust each node
/// is reference-counted so appends can share unchanged older chunks without
/// copying, exactly matching the persistent-structure semantics.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", deny_unknown_fields)]
pub struct ChunkedList<T> {
    /// Values stored in this chunk, in insertion order. Nonempty and at most
    /// `CHUNK_CAPACITY` entries in a valid checkpoint.
    pub values: Vec<T>,
    /// Older chunks, shared immutably across versions of the list.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub previous: Option<Arc<ChunkedList<T>>>,
}

/// Append without modifying the input, copying at most one 64-value chunk.
///
/// `head` is the current list, or `None` for an empty list; the value is
/// retained by move. Returns a new list sharing the unchanged older chunks.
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
/// space, without truncation.
pub fn iterate_chunked_list<'a, T>(
    head: Option<&'a Arc<ChunkedList<T>>>,
) -> impl Iterator<Item = &'a T> {
    let mut chunks: Vec<&'a ChunkedList<T>> = Vec::new();
    let mut current = head.map(|arc| &**arc);
    while let Some(chunk) = current {
        chunks.push(chunk);
        current = chunk.previous.as_deref();
    }
    chunks
        .into_iter()
        .rev()
        .flat_map(|chunk| chunk.values.iter())
}

/// Validate a deserialized checkpoint: every chunk must be nonempty and at
/// most `CHUNK_CAPACITY` values, matching the Zod schema's `.min(1).max(64)`.
///
/// Returns the offending chunk's violation description on failure.
pub fn validate_chunked_list<T>(head: &ChunkedList<T>) -> Result<(), String> {
    let mut current = Some(head);
    while let Some(chunk) = current {
        if chunk.values.is_empty() {
            return Err("chunked list chunk must contain at least 1 value".to_string());
        }
        if chunk.values.len() > CHUNK_CAPACITY {
            return Err(format!(
                "chunked list chunk must contain at most {CHUNK_CAPACITY} values"
            ));
        }
        current = chunk.previous.as_deref();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json;

    #[test]
    fn appends_in_insertion_order_across_chunks() {
        let mut head: Option<Arc<ChunkedList<usize>>> = None;
        for value in 0..200 {
            head = Some(append_chunked_list(head.as_ref(), value));
        }
        let collected: Vec<usize> = iterate_chunked_list(head.as_ref()).copied().collect();
        assert_eq!(collected, (0..200).collect::<Vec<_>>());
    }

    #[test]
    fn shares_unchanged_chunks() {
        let mut head: Option<Arc<ChunkedList<usize>>> = None;
        for value in 0..64 {
            head = Some(append_chunked_list(head.as_ref(), value));
        }
        let full = head.clone().unwrap();
        let next = append_chunked_list(Some(&full), 64);
        let previous = next.previous.as_ref().expect("full chunk is retained");
        assert!(Arc::ptr_eq(previous, &full));
    }

    #[test]
    fn copies_only_the_newest_chunk() {
        let one = append_chunked_list(None, 1usize);
        let two = append_chunked_list(Some(&one), 2);
        assert_eq!(two.values, vec![1, 2]);
        assert!(two.previous.is_none());
        // The original is unchanged: persistence, not mutation.
        assert_eq!(one.values, vec![1]);
    }

    #[test]
    fn rejects_empty_and_oversized_chunks() {
        let empty: ChunkedList<usize> = ChunkedList {
            values: vec![],
            previous: None,
        };
        assert!(validate_chunked_list(&empty).is_err());
        let oversized: ChunkedList<usize> = ChunkedList {
            values: (0..65).collect(),
            previous: None,
        };
        assert!(validate_chunked_list(&oversized).is_err());
        let valid: ChunkedList<usize> = ChunkedList {
            values: vec![1],
            previous: None,
        };
        assert!(validate_chunked_list(&valid).is_ok());
    }

    #[test]
    fn checkpoint_round_trips_as_json() {
        let mut head: Option<Arc<ChunkedList<usize>>> = None;
        for value in 0..70 {
            head = Some(append_chunked_list(head.as_ref(), value));
        }
        let json = serde_json::to_string(head.as_ref().unwrap()).unwrap();
        let parsed: ChunkedList<usize> = serde_json::from_str(&json).unwrap();
        validate_chunked_list(&parsed).unwrap();
        let collected: Vec<usize> = iterate_chunked_list(Some(&Arc::new(parsed)))
            .copied()
            .collect();
        assert_eq!(collected, (0..70).collect::<Vec<_>>());
    }

}
