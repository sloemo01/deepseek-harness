//! Shared branded-identifier construction without assigning protocol ownership.
//!
//! Port of `shared/identity.ts` and `worker/cdp/ids.ts`.

use std::fmt::{Display, Formatter};

/// Validation failure for one Inspector or CDP protocol value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectorProtocolError(pub String);

impl Display for InspectorProtocolError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for InspectorProtocolError {}

/// Convenience result alias for protocol validation.
pub type InspectorResult<T> = Result<T, InspectorProtocolError>;

/// Validate and brand a non-empty identifier received from or sent across a
/// runtime boundary (`inspectorId` in `shared/identity.ts`).
pub fn inspector_id(value: &str, label: &str) -> InspectorResult<String> {
    if value.is_empty() || value.len() > 256 {
        return Err(InspectorProtocolError(format!(
            "inspector protocol: {label} must contain 1 to 256 characters"
        )));
    }
    Ok(value.to_owned())
}

/// Validate and brand a string id allocated or accepted by the CDP adapter
/// (`cdpStringId` in `worker/cdp/ids.ts`).
pub fn cdp_string_id(value: &str, label: &str) -> InspectorResult<String> {
    if value.is_empty() || value.len() > 16_384 {
        return Err(InspectorProtocolError(format!(
            "inspector CDP: {label} must contain 1 to 16384 characters"
        )));
    }
    Ok(value.to_owned())
}

/// Validate and brand a positive numeric id allocated by the CDP adapter
/// (`cdpNumericId` in `worker/cdp/ids.ts`).
pub fn cdp_numeric_id(value: f64, label: &str) -> InspectorResult<f64> {
    if value.fract() != 0.0 || !value.is_finite() || value < 1.0 || value > 9_007_199_254_740_991.0
    {
        return Err(InspectorProtocolError(format!(
            "inspector CDP: {label} must be a positive integer"
        )));
    }
    Ok(value)
}

/// Whether a JSON number is a non-negative safe integer, matching
/// `Number.isSafeInteger(value) && value >= 0` in the oracle.
pub fn is_non_negative_safe_integer(value: f64) -> bool {
    value.fract() == 0.0 && value.is_finite() && value >= 0.0 && value <= 9_007_199_254_740_991.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_id_bounds() {
        assert!(inspector_id("a", "x").is_ok());
        assert!(inspector_id("", "x").is_err());
        assert!(inspector_id(&"a".repeat(256), "x").is_ok());
        assert!(inspector_id(&"a".repeat(257), "x").is_err());
        assert_eq!(
            inspector_id("", "realmId").unwrap_err().0,
            "inspector protocol: realmId must contain 1 to 256 characters"
        );
    }

    #[test]
    fn cdp_string_id_bounds() {
        assert!(cdp_string_id("1", "id").is_ok());
        assert!(cdp_string_id("", "id").is_err());
        assert!(cdp_string_id(&"a".repeat(16_384), "id").is_ok());
        assert!(cdp_string_id(&"a".repeat(16_385), "id").is_err());
    }

    #[test]
    fn cdp_numeric_id_bounds() {
        assert_eq!(cdp_numeric_id(1.0, "id").unwrap(), 1.0);
        assert!(cdp_numeric_id(0.0, "id").is_err());
        assert!(cdp_numeric_id(1.5, "id").is_err());
        assert!(cdp_numeric_id(f64::NAN, "id").is_err());
        assert!(cdp_numeric_id(9_007_199_254_740_992.0, "id").is_err());
    }
}
