//! Lossless-JSON snapshot validation used by the create/append
//! materialization path.
//!
//! CROSS-LANE FACADE: this is a narrow local stand-in for
//! `snapshotJsonValue` from `@deepseek-ai/dsh-util-values`
//! (`packages/util/values/src/index.ts`), whose Rust port lives in
//! `dsh-util-values` unit `u079c` and is not yet implemented. It covers only
//! what the persistence seam needs: whether a `serde_json::Value` round-trips
//! losslessly through the JSON number semantics shared with the TypeScript
//! harness, plus a detached-snapshot convenience. When the values lane lands,
//! this module should be replaced by that crate's implementation.
//!
//! Semantic notes for the port:
//!
//! - In TypeScript every number is an f64; the walker rejects non-finite
//!   numbers and negative zero. A `serde_json::Value` can never hold a
//!   non-finite float (JSON cannot represent one), and `-0.0` cannot arise
//!   from parsing or integer conversion, but a manually constructed
//!   `Number::from_f64(-0.0)` is still refused here for exactness.
//! - Rust integers are exact at any width, but the Session log format is
//!   shared with JavaScript consumers for which integers outside
//!   ±2^53 do not round-trip. Persisting one would write a log the TypeScript
//!   harness misreads, so out-of-range integers count as lossy here.

use dsh_core::ids::MAX_SAFE_INTEGER;
use serde_json::Value;

/// Whether `value` round-trips through JSON without loss under the number
/// semantics shared with the TypeScript harness.
pub fn is_lossless_json_value(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => true,
        Value::Number(number) => {
            if let Some(unsigned) = number.as_u64() {
                unsigned <= MAX_SAFE_INTEGER
            } else if let Some(signed) = number.as_i64() {
                signed.unsigned_abs() <= MAX_SAFE_INTEGER
            } else {
                // f64: serde_json only stores finite numbers; refuse negative
                // zero exactly as the TypeScript walker does.
                number.as_f64() != Some(-0.0)
            }
        }
        Value::Array(items) => items.iter().all(is_lossless_json_value),
        Value::Object(map) => map.values().all(is_lossless_json_value),
    }
}

/// Deeply snapshot `value` when it is losslessly JSON-serializable.
///
/// A `serde_json::Value` is already a detached, canonical JSON tree, so the
/// snapshot is a deep clone; the traversal exists to validate losslessness in
/// the same pass, mirroring `snapshotJsonValue`'s single-traversal contract
/// (the checked value is exactly the value persisted).
pub fn snapshot_json_value(value: &Value) -> Option<Value> {
    if is_lossless_json_value(value) {
        Some(value.clone())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_canonical_json() {
        let value = json!({
            "null": null,
            "bool": true,
            "string": "text",
            "int": 42,
            "neg": -42,
            "float": 1.5,
            "maxSafe": MAX_SAFE_INTEGER,
            "nested": [{"deep": [1, 2, 3]}],
        });
        assert!(is_lossless_json_value(&value));
        assert_eq!(snapshot_json_value(&value), Some(value));
    }

    #[test]
    fn refuses_integers_outside_the_safe_range() {
        let too_large = json!(MAX_SAFE_INTEGER + 1);
        assert!(!is_lossless_json_value(&too_large));
        assert_eq!(snapshot_json_value(&too_large), None);

        let too_small = json!(-(MAX_SAFE_INTEGER as i64) - 1);
        assert!(!is_lossless_json_value(&too_small));

        let nested = json!({"outer": [{"inner": MAX_SAFE_INTEGER + 1}]});
        assert!(!is_lossless_json_value(&nested));
    }

    #[test]
    fn refuses_negative_zero() {
        let negative_zero = Value::Number(serde_json::Number::from_f64(-0.0).unwrap());
        assert!(!is_lossless_json_value(&negative_zero));
    }
}
