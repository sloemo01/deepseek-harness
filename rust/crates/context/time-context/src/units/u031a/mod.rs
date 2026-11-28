//! Time context provider: deterministic UTC/local timestamp formatting for dynamic context.
//!
//! Ported from `packages/context/time-context/src/index.ts`.

use dsh_prelude::chrono::{DateTime, Utc};

/// Render a stable ISO-8601 UTC timestamp context line from epoch milliseconds.
pub fn format_time_context_ms(epoch_ms: i64) -> String {
    let dt = DateTime::<Utc>::from_timestamp_millis(epoch_ms)
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
    format!("Current UTC time: {}", dt.format("%Y-%m-%dT%H:%M:%SZ"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_epoch_ms_as_iso8601_utc() {
        assert_eq!(
            format_time_context_ms(0),
            "Current UTC time: 1970-01-01T00:00:00Z"
        );
    }
}
