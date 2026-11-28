//! Pagination input and validation shared by both listing tools.

use dsh_prelude::serde::{Deserialize, Serialize};

use super::error::ToolArgsError;

/// Entries per page when the model passes no `limit`; part of the
/// model-visible schema.
pub const DEFAULT_PAGE_LIMIT: u64 = 20;
/// Largest accepted `limit`; part of the model-visible schema.
pub const MAX_PAGE_LIMIT: u64 = 100;
/// Largest exact integer in JavaScript's binary64 number type.
const MAX_SAFE_INTEGER_F64: f64 = 9_007_199_254_740_991.0;

/// Optional model pagination arguments.
///
/// The fields are `f64` because the TypeScript contract is JavaScript's
/// `number`, not a Rust integer type. This preserves the externally visible
/// distinction between fractional input (a JSON-Schema type violation), an
/// integer outside the safe range (`ToolArgsError` from `resolvePage`), and a
/// valid safe integer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PageInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<f64>,
}

/// Optional Session selection arguments.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionListInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(flatten)]
    pub page: PageInput,
}

/// Validated count and starting index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedPage {
    pub limit: usize,
    pub offset: usize,
}

/// Resolve pagination before reading any registry or persistence data.
///
/// This intentionally reproduces the oracle's `??` defaulting and
/// `Number.isSafeInteger` checks. In particular, an integral binary64 value
/// numerically above `2^53 - 1` is rejected even though it is an integer.
pub fn resolve_page(input: &PageInput) -> Result<ResolvedPage, ToolArgsError> {
    let limit = input.limit.unwrap_or(DEFAULT_PAGE_LIMIT as f64);
    let offset = input.offset.unwrap_or(0.0);

    if !is_safe_integer(limit) || limit < 1.0 || limit > MAX_PAGE_LIMIT as f64 {
        return Err(ToolArgsError::new(vec![format!(
            "limit must be an integer from 1 to {MAX_PAGE_LIMIT}"
        )]));
    }
    if !is_safe_integer(offset) || offset < 0.0 {
        return Err(ToolArgsError::new(vec![
            "offset must be a non-negative safe integer".to_owned(),
        ]));
    }

    Ok(ResolvedPage {
        limit: limit as usize,
        offset: offset as usize,
    })
}

fn is_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER_F64
}

/// Compute JavaScript `slice(offset, offset + limit)` bounds without Rust's
/// out-of-range slicing panic. An offset beyond the length selects no rows.
pub(crate) fn page_range(len: usize, page: ResolvedPage) -> std::ops::Range<usize> {
    let start = page.offset.min(len);
    let end = page.offset.saturating_add(page.limit).min(len).max(start);
    start..end
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT, PageInput, page_range, resolve_page};

    #[test]
    fn defaults_to_twenty_from_zero() {
        assert_eq!(
            resolve_page(&PageInput::default()).unwrap(),
            super::ResolvedPage {
                limit: DEFAULT_PAGE_LIMIT as usize,
                offset: 0,
            }
        );
    }

    #[test]
    fn accepts_upper_limit() {
        let page = resolve_page(&PageInput {
            limit: Some(MAX_PAGE_LIMIT as f64),
            offset: Some(9.0),
        })
        .unwrap();
        assert_eq!(page.limit, 100);
        assert_eq!(page.offset, 9);
    }

    #[test]
    fn rejects_semantic_bounds_and_unsafe_integers() {
        for input in [
            PageInput {
                limit: Some(0.0),
                offset: None,
            },
            PageInput {
                limit: Some(101.0),
                offset: None,
            },
            PageInput {
                limit: Some(1.5),
                offset: None,
            },
            PageInput {
                limit: None,
                offset: Some(-1.0),
            },
            PageInput {
                limit: None,
                offset: Some(1.5),
            },
            PageInput {
                limit: None,
                offset: Some(9_007_199_254_740_992.0),
            },
        ] {
            assert!(resolve_page(&input).is_err(), "input {input:?} must fail");
        }
    }

    #[test]
    fn overflowing_offset_selects_an_empty_page() {
        assert_eq!(
            page_range(
                2,
                super::ResolvedPage {
                    limit: 1,
                    offset: 3
                }
            ),
            2..2
        );
        assert_eq!(
            page_range(
                3,
                super::ResolvedPage {
                    limit: 2,
                    offset: 1
                }
            ),
            1..3
        );
    }
}
