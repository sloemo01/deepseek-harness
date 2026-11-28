//! Serialized JSON byte accounting used by the output ledger.
//!
//! These functions intentionally measure the bytes JSON serialization would
//! occupy instead of serializing and measuring afterwards. The distinction is
//! observable for large model-produced strings: the runtime can reject or
//! truncate at the exact byte boundary without allocating a second copy.

use serde_json::Value;

/// Bytes contributed by one Unicode scalar inside a JSON string.
fn serialized_char_bytes(ch: char) -> usize {
    match ch {
        '"' | '\\' => 2,
        '\u{08}' | '\t' | '\n' | '\u{0c}' | '\r' => 2,
        ch if ch < '\u{20}' => 6,
        ch => ch.len_utf8(),
    }
}

/// Exact serialized bytes of `text` as a JSON string, or `None` once
/// `max_bytes` is crossed. The returned length includes both quotes.
pub fn json_string_bytes_up_to(text: &str, max_bytes: usize) -> Option<usize> {
    if max_bytes < 2 {
        return None;
    }
    let mut bytes = 2usize;
    for ch in text.chars() {
        bytes = bytes.checked_add(serialized_char_bytes(ch))?;
        if bytes > max_bytes {
            return None;
        }
    }
    Some(bytes)
}

fn number_bytes(value: &serde_json::Number) -> usize {
    // serde_json's number rendering is JSON's shortest round-trip spelling. For
    // finite JavaScript numbers this agrees with JSON.stringify for ordinary
    // decimals and exponent forms; invalid non-finite values cannot be
    // represented by serde_json::Number.
    value.to_string().len()
}

/// Exact serialized bytes of one already-lossless JSON value, or `None` when
/// the value crosses `max_bytes`. Traversal is iterative so adversarial nesting
/// cannot exhaust the native call stack.
pub fn json_value_bytes_up_to(value: &Value, max_bytes: usize) -> Option<usize> {
    enum Task<'a> {
        Value(&'a Value),
        Array(&'a [Value], usize),
        Object(&'a serde_json::Map<String, Value>, Vec<&'a String>, usize),
    }

    let mut bytes = 0usize;
    let mut tasks = vec![Task::Value(value)];
    while let Some(task) = tasks.pop() {
        macro_rules! add {
            ($cost:expr) => {{
                bytes = bytes.checked_add($cost)?;
                if bytes > max_bytes {
                    return None;
                }
            }};
        }
        match task {
            Task::Value(current) => match current {
                Value::Null => add!(4),
                Value::Bool(false) => add!(5),
                Value::Bool(true) => add!(4),
                Value::Number(number) => add!(number_bytes(number)),
                Value::String(text) => {
                    let available = max_bytes.checked_sub(bytes)?;
                    let cost = json_string_bytes_up_to(text, available)?;
                    add!(cost);
                }
                Value::Array(items) => {
                    add!(2);
                    if !items.is_empty() {
                        tasks.push(Task::Array(items, 0));
                    }
                }
                Value::Object(object) => {
                    add!(2);
                    let keys = object.keys().collect::<Vec<_>>();
                    if !keys.is_empty() {
                        tasks.push(Task::Object(object, keys, 0));
                    }
                }
            },
            Task::Array(items, index) => {
                if index > 0 {
                    add!(1);
                }
                let item = items.get(index)?;
                if index + 1 < items.len() {
                    tasks.push(Task::Array(items, index + 1));
                }
                tasks.push(Task::Value(item));
            }
            Task::Object(object, keys, index) => {
                if index > 0 {
                    add!(1);
                }
                let key = keys.get(index)?;
                let available = max_bytes.checked_sub(bytes)?;
                let key_cost = json_string_bytes_up_to(key, available)?;
                // One additional byte is the colon separator.
                add!(key_cost.checked_add(1)?);
                let item = object.get(*key)?;
                if index + 1 < keys.len() {
                    tasks.push(Task::Object(object, keys, index + 1));
                }
                tasks.push(Task::Value(item));
            }
        }
    }
    Some(bytes)
}

/// The longest Unicode-scalar-aligned prefix whose JSON string serialization,
/// including surrounding quotes, fits `max_bytes`.
pub fn truncate_json_string_bytes(text: &str, max_bytes: usize) -> String {
    if max_bytes < 2 {
        return String::new();
    }
    let mut bytes = 2usize;
    let mut end = 0usize;
    for (index, ch) in text.char_indices() {
        let cost = serialized_char_bytes(ch);
        if bytes + cost > max_bytes {
            break;
        }
        bytes += cost;
        end = index + ch.len_utf8();
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn string_measurement_counts_json_escapes_and_utf8() {
        assert_eq!(json_string_bytes_up_to("abc", 5), Some(5));
        assert_eq!(json_string_bytes_up_to("a\nb", 6), Some(6));
        assert_eq!(json_string_bytes_up_to("é", 4), Some(4));
        assert_eq!(json_string_bytes_up_to("😀", 6), Some(6));
        assert_eq!(json_string_bytes_up_to("😀", 5), None);
    }

    #[test]
    fn truncation_preserves_scalar_boundaries() {
        assert_eq!(truncate_json_string_bytes("ab😀cd", 7), "ab");
        assert_eq!(truncate_json_string_bytes("ab😀cd", 9), "ab😀c");
        assert_eq!(truncate_json_string_bytes("a\n", 5), "a\n");
    }

    #[test]
    fn value_measurement_is_iterative_and_exact() {
        let value = json!({"a":[true,null,"x"],"b":{"c":1}});
        let serialized = serde_json::to_string(&value).unwrap();
        assert_eq!(
            json_value_bytes_up_to(&value, serialized.len()),
            Some(serialized.len())
        );
        assert_eq!(json_value_bytes_up_to(&value, serialized.len() - 1), None);
    }
}
