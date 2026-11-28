//! Pure provider-independent predicates for logical sessions and event text.

use super::config::{SessionQueryError, SessionQueryResult};
use super::types::{
    SessionAvailability, SessionEventResultFilter, SessionEventSearchDocument, SessionRecord,
    SessionResultFilter, SessionResultRange,
};

fn invalid(detail: impl Into<String>) -> SessionQueryError {
    SessionQueryError::invalid_filter(detail)
}

fn validate_range(name: &str, range: SessionResultRange) -> SessionQueryResult<SessionResultRange> {
    if range.from.is_some_and(|value| !value.is_finite()) {
        return Err(invalid(format!("{name} filter from must be finite")));
    }
    if range.to.is_some_and(|value| !value.is_finite()) {
        return Err(invalid(format!("{name} filter to must be finite")));
    }
    if let (Some(from), Some(to)) = (range.from, range.to) {
        if from > to {
            return Err(invalid(format!(
                "{name} filter from must be less than or equal to to"
            )));
        }
    }
    Ok(range)
}

fn matches_range(value: f64, range: SessionResultRange) -> bool {
    range.from.is_none_or(|from| value >= from) && range.to.is_none_or(|to| value <= to)
}

fn normalize_unicode_case(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Compile a literal case-insensitive, whitespace-flexible semantic-text match.
/// Rust represents the compiled predicate as a normalized needle: both sides
/// collapse Unicode whitespace exactly as the TS RegExp's `\s+` bridges do.
pub fn compile_session_text_filter(text: &str) -> SessionQueryResult<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(SessionQueryError::new(
            "session text filter must contain non-whitespace text",
            super::config::SessionQueryErrorCode::InvalidFilter,
        ));
    }
    Ok(normalize_unicode_case(trimmed))
}

pub fn text_filter_matches(needle: &str, haystack: &str) -> bool {
    normalize_unicode_case(haystack).contains(needle)
}

fn range(filter: &SessionEventResultFilter) -> Option<SessionResultRange> {
    match filter {
        SessionEventResultFilter::Seq { from, to }
        | SessionEventResultFilter::Time { from, to } => Some(SessionResultRange {
            from: *from,
            to: *to,
        }),
        _ => None,
    }
}

/// Apply ANDed logical-session filters while preserving input order.
pub fn filter_session_results(
    records: &[SessionRecord],
    filters: &[SessionResultFilter],
) -> SessionQueryResult<Vec<SessionRecord>> {
    materialize_session_result_filters(filters)?;
    Ok(records
        .iter()
        .filter(|record| {
            filters.iter().all(|filter| match filter {
                SessionResultFilter::Id { values } => values.contains(&record.header.id),
                SessionResultFilter::Cwd { values } => values.contains(&record.header.cwd),
                SessionResultFilter::CreatedAt { from, to } => matches_range(
                    record.header.created_at as f64,
                    SessionResultRange {
                        from: *from,
                        to: *to,
                    },
                ),
                SessionResultFilter::Parent { values } => {
                    values.contains(&record.header.parent_session)
                }
                SessionResultFilter::Availability { values } => values.iter().any(|value| {
                    matches!(value, SessionAvailability::Live) && record.live
                        || matches!(value, SessionAvailability::Persisted) && record.persisted
                }),
            })
        })
        .cloned()
        .collect())
}

/// Apply ANDed event filters to extracted semantic documents.
pub fn filter_session_event_documents(
    documents: &[SessionEventSearchDocument],
    filters: &[SessionEventResultFilter],
) -> SessionQueryResult<Vec<SessionEventSearchDocument>> {
    materialize_session_event_result_filters(filters)?;
    let mut compiled = Vec::new();
    for filter in filters {
        if let SessionEventResultFilter::Text { text } = filter {
            compiled.push(compile_session_text_filter(text)?);
        }
    }
    Ok(documents
        .iter()
        .filter(|document| {
            filters.iter().all(|filter| match filter {
                SessionEventResultFilter::Seq { .. } => {
                    let range = range(filter).expect("seq range");
                    matches_range(document.record.seq as f64, range)
                }
                SessionEventResultFilter::Time { .. } => {
                    let range = range(filter).expect("time range");
                    matches_range(document.record.time as f64, range)
                }
                SessionEventResultFilter::Type { values } => {
                    values.contains(&document.record.event_type)
                }
                SessionEventResultFilter::Surface { values } => {
                    values.contains(&document.record.surface)
                }
                SessionEventResultFilter::Text { text } => {
                    let needle = compile_session_text_filter(text).expect("validated");
                    text_filter_matches(&needle, &document.text)
                }
            })
        })
        .cloned()
        .collect())
}

/// Copy and validate logical-session filters before an asynchronous boundary.
pub fn materialize_session_result_filters(
    filters: &[SessionResultFilter],
) -> SessionQueryResult<Vec<SessionResultFilter>> {
    for filter in filters {
        match filter {
            SessionResultFilter::Id { values } if values.iter().any(String::is_empty) => {
                return Err(invalid("id filter values must be an array of strings"));
            }
            SessionResultFilter::CreatedAt { from, to } => {
                validate_range(
                    "created-at",
                    SessionResultRange {
                        from: *from,
                        to: *to,
                    },
                )?;
            }
            SessionResultFilter::Availability { values } if values.is_empty() => {
                // Empty OR clauses are meaningful false in TS; retain them.
            }
            _ => {}
        }
    }
    Ok(filters.to_vec())
}

/// Copy and validate event filters before an asynchronous boundary.
pub fn materialize_session_event_result_filters(
    filters: &[SessionEventResultFilter],
) -> SessionQueryResult<Vec<SessionEventResultFilter>> {
    for filter in filters {
        match filter {
            SessionEventResultFilter::Seq { from, to } => {
                validate_range(
                    "seq",
                    SessionResultRange {
                        from: *from,
                        to: *to,
                    },
                )?;
            }
            SessionEventResultFilter::Time { from, to } => {
                validate_range(
                    "time",
                    SessionResultRange {
                        from: *from,
                        to: *to,
                    },
                )?;
            }
            SessionEventResultFilter::Text { text } => {
                compile_session_text_filter(text)?;
            }
            _ => {}
        }
    }
    Ok(filters.to_vec())
}
