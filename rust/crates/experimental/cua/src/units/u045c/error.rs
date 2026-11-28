//! Stable machine-readable native and host-side CUA failures (`native-client.ts`).

/// Native refusal, transport failure, or host-side CUA refusal with a stable
/// machine-readable code. Display follows the exact wire format `CODE: message`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeError {
    pub code: String,
    pub message: String,
    /// Original failure when available, rendered as a nested display string.
    pub cause: Option<Box<NativeError>>,
}

impl NativeError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            cause: None,
        }
    }
    pub fn with_cause(
        code: impl Into<String>,
        message: impl Into<String>,
        cause: NativeError,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            cause: Some(Box::new(cause)),
        }
    }
    /// The full message exactly as the TypeScript `Error.message` carries it: `CODE: message`.
    pub fn full_message(&self) -> String {
        format!("{}: {}", self.code, self.message)
    }
}

impl std::fmt::Display for NativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for NativeError {}

/// `connectionFailure`: an existing NativeError is never re-wrapped. Non-native
/// causes (I/O failures) arrive as strings and wrap with the transport code.
pub enum ConnectionCause {
    Native(NativeError),
    Other(String),
}

pub fn connection_failure(code: &str, message: &str, cause: ConnectionCause) -> NativeError {
    match cause {
        ConnectionCause::Native(error) => error,
        ConnectionCause::Other(text) => NativeError {
            code: code.into(),
            message: message.into(),
            cause: Some(Box::new(NativeError::new("CAUSE", text))),
        },
    }
}

/// Aggregated operation plus cleanup failure, mirroring the TypeScript `AggregateError`
/// message and preserving both causes in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AggregateFailure {
    pub errors: Vec<NativeError>,
    pub message: String,
}

impl std::fmt::Display for AggregateFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for AggregateFailure {}

/// One operation or cleanup failure; aggregates flatten exactly like the TypeScript
/// `combineFailures` helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationFailure {
    Single(NativeError),
    Aggregate(AggregateFailure),
}

impl OperationFailure {
    pub fn single(error: NativeError) -> Self {
        Self::Single(error)
    }
}

/// Preserve the original failure together with any distinct cleanup failure.
/// Identical failures collapse; an aggregate already containing the other side is
/// returned unchanged; otherwise both failures aggregate in `original, cleanup` order.
pub fn combine_failures(original: OperationFailure, cleanup: OperationFailure) -> OperationFailure {
    if original == cleanup {
        return original;
    }
    let contains = |aggregate: &AggregateFailure, other: &OperationFailure| {
        aggregate.errors.iter().any(|error| match other {
            OperationFailure::Single(single) => error == single,
            OperationFailure::Aggregate(_) => false,
        })
    };
    match (&original, &cleanup) {
        (OperationFailure::Aggregate(aggregate), OperationFailure::Single(_))
            if contains(aggregate, &cleanup) =>
        {
            original
        }
        (OperationFailure::Single(_), OperationFailure::Aggregate(aggregate))
            if contains(aggregate, &original) =>
        {
            cleanup
        }
        _ => {
            let mut errors = Vec::new();
            let push = |failure: &OperationFailure, acc: &mut Vec<NativeError>| match failure {
                OperationFailure::Single(error) => acc.push(error.clone()),
                OperationFailure::Aggregate(aggregate) => {
                    acc.extend(aggregate.errors.iter().cloned())
                }
            };
            push(&original, &mut errors);
            push(&cleanup, &mut errors);
            let message = format!(
                "Native operation and cleanup failed.\nOperation: {}\nCleanup: {}",
                failure_text(&original),
                failure_text(&cleanup)
            );
            OperationFailure::Aggregate(AggregateFailure { errors, message })
        }
    }
}

fn failure_text(failure: &OperationFailure) -> String {
    match failure {
        OperationFailure::Single(error) => error.full_message(),
        OperationFailure::Aggregate(aggregate) => aggregate.message.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_uses_wire_format() {
        let error = NativeError::new(
            "NATIVE_EOF",
            "Native connection ended; acquire fresh application handles",
        );
        assert_eq!(
            error.to_string(),
            "NATIVE_EOF: Native connection ended; acquire fresh application handles"
        );
    }

    #[test]
    fn identical_failures_collapse() {
        let failure = OperationFailure::single(NativeError::new("A", "a"));
        assert_eq!(combine_failures(failure.clone(), failure.clone()), failure);
    }

    #[test]
    fn distinct_failures_aggregate_in_order() {
        let first = OperationFailure::single(NativeError::new("A", "operation"));
        let second = OperationFailure::single(NativeError::new("B", "cleanup"));
        let combined = combine_failures(first, second);
        let OperationFailure::Aggregate(aggregate) = combined else {
            panic!("expected aggregate")
        };
        assert_eq!(aggregate.errors.len(), 2);
        assert_eq!(aggregate.errors[0].code, "A");
        assert_eq!(aggregate.errors[1].code, "B");
        assert!(
            aggregate
                .message
                .starts_with("Native operation and cleanup failed.\nOperation: ")
        );
    }
}
