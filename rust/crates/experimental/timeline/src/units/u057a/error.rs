use std::fmt;

/// Coded failure used by Timeline parsing, validation, persistence, and tool execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineError {
    pub message: String,
    pub code: Option<&'static str>,
}

impl TimelineError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }

    pub fn coded(message: impl Into<String>, code: &'static str) -> Self {
        Self {
            message: message.into(),
            code: Some(code),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::coded(message, "TIMELINE_INVALID_ARGUMENT")
    }

    pub fn persistence(message: impl Into<String>) -> Self {
        Self::coded(message, "TIMELINE_PERSISTENCE")
    }
}

impl fmt::Display for TimelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TimelineError {}

pub type TimelineResult<T> = Result<T, TimelineError>;

pub fn invalid(field: &str, detail: impl fmt::Display) -> TimelineError {
    TimelineError::invalid_argument(format!("Invalid {field}: {detail}"))
}

pub fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

pub fn require_id(value: &str, field: &str) -> TimelineResult<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() || utf16_len(trimmed) > 80 || trimmed.len() != value.len() {
        return Err(invalid(
            field,
            "expected a non-empty identifier of at most 80 characters",
        ));
    }
    Ok(())
}

pub fn require_text(value: &str, field: &str, max: usize, min: usize) -> TimelineResult<()> {
    // Zod's `.trim()` pipe transforms before both minimum and maximum validation.
    let trimmed = value.trim();
    let length = utf16_len(trimmed);
    if length < min || length > max {
        return Err(invalid(field, format!("expected {min}–{max} characters")));
    }
    Ok(())
}
