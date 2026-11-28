//! Rust port of `packages/util/chunked-list` (unit `u074c`).
//!
//! Persistent append-only lists with bounded copying and JSON checkpoint
//! validation. Values within each chunk follow insertion order. Callers treat
//! nodes, arrays, and stored values as immutable; operations share values and
//! older chunks. Sharing is expressed with `Arc` in Rust.

use std::fmt;
use std::sync::Arc;

use dsh_prelude::serde::de;
use dsh_prelude::serde::{Deserialize, Deserializer, Serialize};
use dsh_prelude::serde_json::Value;

const CHUNK_CAPACITY: usize = 64;
const VALUES_TOO_SMALL: &str = "Too small: expected array to have >=1 items";
const VALUES_TOO_BIG: &str = "Too big: expected array to have <=64 items";

/// Newest chunk of an immutable list; `None` represents the empty list.
///
/// The TypeScript original is a plain linked object chain. In Rust each node
/// is reference-counted so appends can share unchanged older chunks without
/// copying, exactly matching the persistent-structure semantics.
#[derive(Debug, Clone, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ChunkedList<T> {
    /// Values stored in this chunk, in insertion order. Nonempty and at most
    /// `CHUNK_CAPACITY` entries in a valid checkpoint. Each value is shared by
    /// reference when an append copies this newest chunk.
    pub values: Vec<Arc<T>>,
    /// Older chunks, shared immutably across versions of the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<Arc<ChunkedList<T>>>,
}

impl<'de, T> Deserialize<'de> for ChunkedList<T>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(
            crate = "dsh_prelude::serde",
            deny_unknown_fields,
            bound(deserialize = "T: Deserialize<'de>")
        )]
        struct Wire<T> {
            values: Vec<Arc<T>>,
            #[serde(default, deserialize_with = "deserialize_previous")]
            previous: Option<Arc<ChunkedList<T>>>,
        }

        let wire = Wire::deserialize(deserializer)?;
        validate_chunk_bounds::<Arc<T>, D::Error>(&wire.values)?;
        Ok(Self {
            values: wire.values,
            previous: wire.previous,
        })
    }
}

/// Deserialize a present `previous` field. Unlike `Option`'s default impl,
/// this rejects JSON `null`, matching Zod's `.optional()` object field.
fn deserialize_previous<'de, D, T>(deserializer: D) -> Result<Option<Arc<ChunkedList<T>>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Arc::<ChunkedList<T>>::deserialize(deserializer).map(Some)
}

fn validate_chunk_bounds<T, E>(values: &[T]) -> Result<(), E>
where
    E: de::Error,
{
    if values.is_empty() {
        return Err(E::custom(VALUES_TOO_SMALL));
    }
    if values.len() > CHUNK_CAPACITY {
        return Err(E::custom(VALUES_TOO_BIG));
    }
    Ok(())
}

/// Append without modifying the input, copying at most one 64-value chunk.
///
/// `head` is the current list, or `None` for an empty list; the value is
/// retained by move. Returns a new list sharing the unchanged older chunks.
pub fn append_chunked_list<T>(head: Option<&Arc<ChunkedList<T>>>, value: T) -> Arc<ChunkedList<T>> {
    match head {
        None => Arc::new(ChunkedList {
            values: vec![Arc::new(value)],
            previous: None,
        }),
        Some(head) if head.values.len() == CHUNK_CAPACITY => Arc::new(ChunkedList {
            values: vec![Arc::new(value)],
            previous: Some(Arc::clone(head)),
        }),
        Some(head) => {
            let mut values = head.values.clone();
            values.push(Arc::new(value));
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
        .flat_map(|chunk| chunk.values.iter().map(Arc::as_ref))
}

/// One segment in the path to a checkpoint validation issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkedListSchemaPathSegment {
    /// An object field.
    Key(String),
    /// An array index.
    Index(usize),
}

/// The structural validation failure category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkedListSchemaIssueCode {
    /// A value had the wrong JSON type.
    InvalidType,
    /// A chunk had no values.
    TooSmall,
    /// A chunk exceeded the fixed capacity.
    TooBig,
    /// A chunk object contained fields outside `values` and `previous`.
    UnrecognizedKeys,
    /// Caller-owned value validation rejected one stored value.
    InvalidValue,
}

/// One checkpoint validation issue, with a Zod-like path and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkedListSchemaIssue {
    /// Failure category.
    pub code: ChunkedListSchemaIssueCode,
    /// Path from the checkpoint root to the invalid input.
    pub path: Vec<ChunkedListSchemaPathSegment>,
    /// Human-readable validation message.
    pub message: String,
}

/// Validation failure for a chunked-list checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkedListSchemaError {
    /// Every issue discovered while validating independent fields and values.
    pub issues: Vec<ChunkedListSchemaIssue>,
}

impl fmt::Display for ChunkedListSchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, issue) in self.issues.iter().enumerate() {
            if index != 0 {
                write!(f, "; ")?;
            }
            write!(f, "{}", issue.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for ChunkedListSchemaError {}

/// Recursive checkpoint validator using caller-owned validation for each
/// stored value.
///
/// This is the Rust analogue of the TypeScript Zod schema factory: the caller
/// supplies the value parser, while this type owns object strictness, chunk
/// bounds, recursion, optional `previous`, and issue paths.
pub struct ChunkedListSchema<F> {
    value_schema: F,
}

/// Validate nonempty list checkpoints, including every stored value and chunk
/// size. `value_schema` parses one raw JSON value into the caller's stored
/// type; returning `Err` marks that array element invalid.
pub fn chunked_list_schema<T, E, F>(value_schema: F) -> ChunkedListSchema<F>
where
    F: Fn(&Value) -> Result<T, E>,
{
    ChunkedListSchema { value_schema }
}

impl<F> ChunkedListSchema<F> {
    /// Parse and validate one raw JSON checkpoint.
    pub fn parse<T, E>(&self, input: &Value) -> Result<ChunkedList<T>, ChunkedListSchemaError>
    where
        F: Fn(&Value) -> Result<T, E>,
        E: fmt::Display,
    {
        let mut issues = Vec::new();
        let mut path = Vec::new();
        let parsed = parse_schema_node(&self.value_schema, input, &mut path, &mut issues);
        if issues.is_empty()
            && let Some(parsed) = parsed
        {
            return Ok(parsed);
        }
        Err(ChunkedListSchemaError { issues })
    }
}

fn parse_schema_node<T, E, F>(
    value_schema: &F,
    input: &Value,
    path: &mut Vec<ChunkedListSchemaPathSegment>,
    issues: &mut Vec<ChunkedListSchemaIssue>,
) -> Option<ChunkedList<T>>
where
    F: Fn(&Value) -> Result<T, E>,
    E: fmt::Display,
{
    let initial_issue_count = issues.len();
    let Some(object) = input.as_object() else {
        push_invalid_type(path, "object", Some(input), issues);
        return None;
    };

    let values = match object.get("values") {
        Some(Value::Array(raw_values)) => {
            path.push(ChunkedListSchemaPathSegment::Key("values".to_string()));
            if raw_values.is_empty() {
                push_schema_issue(
                    path,
                    ChunkedListSchemaIssueCode::TooSmall,
                    VALUES_TOO_SMALL.to_string(),
                    issues,
                );
            }
            if raw_values.len() > CHUNK_CAPACITY {
                push_schema_issue(
                    path,
                    ChunkedListSchemaIssueCode::TooBig,
                    VALUES_TOO_BIG.to_string(),
                    issues,
                );
            }
            let mut values = Vec::with_capacity(raw_values.len());
            // Zod's maximum-size check short-circuits item validation for
            // oversized arrays.
            if raw_values.len() <= CHUNK_CAPACITY {
                for (index, raw_value) in raw_values.iter().enumerate() {
                    path.push(ChunkedListSchemaPathSegment::Index(index));
                    match value_schema(raw_value) {
                        Ok(value) => values.push(Arc::new(value)),
                        Err(error) => push_schema_issue(
                            path,
                            ChunkedListSchemaIssueCode::InvalidValue,
                            error.to_string(),
                            issues,
                        ),
                    }
                    path.pop();
                }
            }
            path.pop();
            Some(values)
        }
        present => {
            path.push(ChunkedListSchemaPathSegment::Key("values".to_string()));
            push_invalid_type(path, "array", present, issues);
            path.pop();
            None
        }
    };

    let previous = match object.get("previous") {
        None => Some(None),
        Some(raw_previous) => {
            path.push(ChunkedListSchemaPathSegment::Key("previous".to_string()));
            let previous = if raw_previous.is_null() {
                push_invalid_type(path, "object", Some(raw_previous), issues);
                None
            } else {
                parse_schema_node(value_schema, raw_previous, path, issues)
                    .map(|node| Some(Arc::new(node)))
            };
            path.pop();
            previous
        }
    };

    let unknown_keys: Vec<&str> = object
        .keys()
        .map(String::as_str)
        .filter(|key| *key != "values" && *key != "previous")
        .collect();
    if !unknown_keys.is_empty() {
        let quoted = unknown_keys
            .iter()
            .map(|key| format!("\"{key}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let message = if unknown_keys.len() == 1 {
            format!("Unrecognized key: {quoted}")
        } else {
            format!("Unrecognized keys: {quoted}")
        };
        push_schema_issue(
            path,
            ChunkedListSchemaIssueCode::UnrecognizedKeys,
            message,
            issues,
        );
    }

    match (values, previous) {
        (Some(values), Some(previous)) if issues.len() == initial_issue_count => {
            Some(ChunkedList { values, previous })
        }
        _ => None,
    }
}

fn push_invalid_type(
    path: &[ChunkedListSchemaPathSegment],
    expected: &str,
    received: Option<&Value>,
    issues: &mut Vec<ChunkedListSchemaIssue>,
) {
    let received = received.map(json_type_name).unwrap_or("undefined");
    push_schema_issue(
        path,
        ChunkedListSchemaIssueCode::InvalidType,
        format!("Invalid input: expected {expected}, received {received}"),
        issues,
    );
}

fn push_schema_issue(
    path: &[ChunkedListSchemaPathSegment],
    code: ChunkedListSchemaIssueCode,
    message: String,
    issues: &mut Vec<ChunkedListSchemaIssue>,
) {
    issues.push(ChunkedListSchemaIssue {
        code,
        path: path.to_vec(),
        message,
    });
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Validate a deserialized checkpoint: every chunk must be nonempty and at
/// most `CHUNK_CAPACITY` values, matching the Zod schema's `.min(1).max(64)`.
///
/// Returns the offending chunk's violation description on failure.
pub fn validate_chunked_list<T>(head: &ChunkedList<T>) -> Result<(), String> {
    let mut current = Some(head);
    while let Some(chunk) = current {
        if chunk.values.is_empty() {
            return Err(VALUES_TOO_SMALL.to_string());
        }
        if chunk.values.len() > CHUNK_CAPACITY {
            return Err(VALUES_TOO_BIG.to_string());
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
        assert_eq!(
            iterate_chunked_list(Some(&two))
                .copied()
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert!(two.previous.is_none());
        // The original is unchanged: persistence, not mutation.
        assert_eq!(
            iterate_chunked_list(Some(&one))
                .copied()
                .collect::<Vec<_>>(),
            vec![1]
        );
    }

    #[test]
    fn copied_chunks_share_stored_values_by_reference() {
        struct NotClone;
        let one = append_chunked_list(None, NotClone);
        let two = append_chunked_list(Some(&one), NotClone);
        assert!(Arc::ptr_eq(&one.values[0], &two.values[0]));
    }

    #[test]
    fn rejects_empty_and_oversized_chunks() {
        let empty: ChunkedList<usize> = ChunkedList {
            values: vec![],
            previous: None,
        };
        assert!(validate_chunked_list(&empty).is_err());
        let oversized: ChunkedList<usize> = ChunkedList {
            values: (0..65).map(Arc::new).collect(),
            previous: None,
        };
        assert!(validate_chunked_list(&oversized).is_err());
        let valid: ChunkedList<usize> = ChunkedList {
            values: vec![Arc::new(1)],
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

    #[test]
    fn serde_rejects_invalid_checkpoint_structure() {
        let oversized = format!(
            "{{\"values\":[{}]}}",
            (0..65)
                .map(|value| value.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        for json in [
            "{\"values\":[]}",
            oversized.as_str(),
            "{\"values\":[\"invalid\"]}",
            "{\"values\":[0],\"extra\":true}",
            "{\"values\":[0],\"previous\":null}",
            "{\"values\":[0],\"previous\":{\"values\":[]}}",
            "{\"values\":[0],\"previous\":{\"values\":[\"invalid\"]}}",
            "{\"values\":[0],\"previous\":{\"values\":[1],\"extra\":true}}",
        ] {
            assert!(
                serde_json::from_str::<ChunkedList<usize>>(json).is_err(),
                "accepted invalid checkpoint: {json}"
            );
        }
    }

    #[test]
    fn schema_parses_checkpoint_with_caller_value_validation() {
        let schema = chunked_list_schema(|value| serde_json::from_value::<f64>(value.clone()));
        let checkpoint = serde_json::json!({
            "values": [1.0, 2.5],
            "previous": {"values": [0.0]},
        });
        let parsed: ChunkedList<f64> = schema.parse(&checkpoint).unwrap();
        assert_eq!(
            parsed
                .values
                .iter()
                .map(|value| **value)
                .collect::<Vec<_>>(),
            vec![1.0, 2.5]
        );
        assert_eq!(
            parsed
                .previous
                .as_ref()
                .expect("previous chunk")
                .values
                .iter()
                .map(|value| **value)
                .collect::<Vec<_>>(),
            vec![0.0]
        );
    }

    #[test]
    fn schema_rejects_null_previous_with_zod_like_issue() {
        let schema = chunked_list_schema(|value| serde_json::from_value::<f64>(value.clone()));
        let checkpoint = serde_json::json!({"values": [0.0], "previous": null});
        let error = schema.parse::<f64, _>(&checkpoint).unwrap_err();
        assert_eq!(error.issues.len(), 1);
        assert_eq!(
            error.issues[0].code,
            ChunkedListSchemaIssueCode::InvalidType
        );
        assert_eq!(
            error.issues[0].path,
            vec![ChunkedListSchemaPathSegment::Key("previous".to_string())]
        );
        assert_eq!(
            error.issues[0].message,
            "Invalid input: expected object, received null"
        );
    }

    #[test]
    fn schema_accumulates_independent_checkpoint_issues() {
        let schema = chunked_list_schema(|value| serde_json::from_value::<f64>(value.clone()));
        let checkpoint = serde_json::json!({"values": [], "extra": true});
        let error = schema.parse::<f64, _>(&checkpoint).unwrap_err();
        assert_eq!(
            error
                .issues
                .iter()
                .map(|issue| issue.code)
                .collect::<Vec<_>>(),
            vec![
                ChunkedListSchemaIssueCode::TooSmall,
                ChunkedListSchemaIssueCode::UnrecognizedKeys,
            ]
        );
        assert_eq!(error.issues[0].message, VALUES_TOO_SMALL);
        assert_eq!(error.issues[1].message, "Unrecognized key: \"extra\"");
    }

    #[test]
    fn schema_oversized_chunks_report_only_the_size_issue() {
        let schema = chunked_list_schema(|value| serde_json::from_value::<f64>(value.clone()));
        let checkpoint = serde_json::json!({"values": vec!["invalid"; 65]});
        let error = schema.parse::<f64, _>(&checkpoint).unwrap_err();
        assert_eq!(
            error
                .issues
                .iter()
                .map(|issue| issue.code)
                .collect::<Vec<_>>(),
            vec![ChunkedListSchemaIssueCode::TooBig]
        );
    }

    #[test]
    fn schema_rejects_invalid_nested_values_and_unknown_fields() {
        let schema = chunked_list_schema(|value| serde_json::from_value::<f64>(value.clone()));
        for checkpoint in [
            serde_json::json!({"values": []}),
            serde_json::json!({"values": vec![0.0; 65]}),
            serde_json::json!({"values": ["invalid"]}),
            serde_json::json!({"values": [0.0], "extra": true}),
            serde_json::json!({"values": [0.0], "previous": {"values": []}}),
            serde_json::json!({"values": [0.0], "previous": {"values": vec![0.0; 65]}}),
            serde_json::json!({"values": [0.0], "previous": {"values": ["invalid"]}}),
            serde_json::json!({"values": [0.0], "previous": {"values": [1.0], "extra": true}}),
        ] {
            assert!(
                schema.parse::<f64, _>(&checkpoint).is_err(),
                "accepted invalid checkpoint: {checkpoint}"
            );
        }
    }
}
