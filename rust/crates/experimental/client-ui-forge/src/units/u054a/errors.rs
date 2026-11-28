//! Remote error values and the failure-to-error mappings of the forge panel controller.
//!
//! Mirrors the error helpers of `packages/experimental/client-ui-forge/src/index.ts`:
//! `readError`, `reviewError`, `actionError`, and `diffing` keep the wire-visible
//! `forgePanel/*` codes stable for every provider and local-diff failure kind.

use crate::units::u044::local_diff::DiffError;
use crate::units::u044::types::{
    ForgeActionFailure, ForgeActionFailureCode, ForgeFailure, ForgeFailureCode,
};

/// Largest timer delay the Host accepts, matching Node's `MAX_TIMER_DELAY_MS` (2^31 - 1).
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

/// An error a Remote method throws, carried to the client as a typed failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
}

impl RemoteError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteError {}

/**
 * Report why the code host did not provide a diff or file.
 *
 * `too-large` becomes `forgePanel/diff-too-large`, `stale` becomes
 * `forgePanel/stale-head`, and every other failure becomes
 * `forgePanel/diff-failed`, each with the provider's message.
 */
pub fn read_error(failure: &ForgeFailure) -> RemoteError {
    match failure.code {
        ForgeFailureCode::TooLarge => {
            RemoteError::new("forgePanel/diff-too-large", failure.message.clone())
        }
        ForgeFailureCode::Stale => {
            RemoteError::new("forgePanel/stale-head", failure.message.clone())
        }
        ForgeFailureCode::NotFound
        | ForgeFailureCode::Unauthenticated
        | ForgeFailureCode::RateLimited
        | ForgeFailureCode::Unsupported
        | ForgeFailureCode::Unavailable => {
            RemoteError::new("forgePanel/diff-failed", failure.message.clone())
        }
    }
}

/**
 * Report why the code host did not provide review threads.
 *
 * `stale` becomes `forgePanel/stale-head`, `unsupported` becomes
 * `forgePanel/review-unsupported`, and every other failure becomes
 * `forgePanel/review-failed`, each with the provider's message.
 */
pub fn review_error(failure: &ForgeFailure) -> RemoteError {
    match failure.code {
        ForgeFailureCode::Stale => {
            RemoteError::new("forgePanel/stale-head", failure.message.clone())
        }
        ForgeFailureCode::Unsupported => {
            RemoteError::new("forgePanel/review-unsupported", failure.message.clone())
        }
        ForgeFailureCode::NotFound
        | ForgeFailureCode::Unauthenticated
        | ForgeFailureCode::TooLarge
        | ForgeFailureCode::RateLimited
        | ForgeFailureCode::Unavailable => {
            RemoteError::new("forgePanel/review-failed", failure.message.clone())
        }
    }
}

/**
 * Report a failed change request action, separating a head that moved since
 * the user confirmed it: `stale` becomes `forgePanel/stale-head`, `unknown`
 * becomes `forgePanel/action-unknown`, and the rest `forgePanel/action-failed`.
 */
pub fn action_error(failure: &ForgeActionFailure) -> RemoteError {
    let code = match failure.code {
        ForgeActionFailureCode::Stale => "forgePanel/stale-head",
        ForgeActionFailureCode::Unknown => "forgePanel/action-unknown",
        _ => "forgePanel/action-failed",
    };
    RemoteError::new(code, failure.message.clone())
}

/**
 * Settle a local diff read, reporting its size limit, its filter configuration,
 * a missing fork point, a missing base branch, and chosen commits that are not
 * on the branch as Remote errors. Other failures pass through unchanged.
 */
pub fn diffing_error(error: &DiffError) -> Option<RemoteError> {
    match error {
        DiffError::FilterConfig(message) => Some(RemoteError::new(
            "forgePanel/filter-config-failed",
            message.clone(),
        )),
        DiffError::TooLarge(message) => Some(RemoteError::new(
            "forgePanel/diff-too-large",
            message.clone(),
        )),
        DiffError::NoForkPoint => Some(RemoteError::new(
            "forgePanel/no-fork-point",
            error.to_string(),
        )),
        DiffError::BaseMissing(message) => {
            Some(RemoteError::new("forgePanel/base-missing", message.clone()))
        }
        DiffError::CommitsMissing(message) => Some(RemoteError::new(
            "forgePanel/commits-missing",
            message.clone(),
        )),
        DiffError::CommitsNotLinear(message) => Some(RemoteError::new(
            "forgePanel/commits-not-linear",
            message.clone(),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(code: ForgeFailureCode) -> ForgeFailure {
        ForgeFailure {
            code,
            message: "why".to_string(),
        }
    }

    #[test]
    fn read_error_maps_every_code() {
        assert_eq!(
            read_error(&failure(ForgeFailureCode::TooLarge)).code,
            "forgePanel/diff-too-large"
        );
        assert_eq!(
            read_error(&failure(ForgeFailureCode::Stale)).code,
            "forgePanel/stale-head"
        );
        for code in [
            ForgeFailureCode::NotFound,
            ForgeFailureCode::Unauthenticated,
            ForgeFailureCode::RateLimited,
            ForgeFailureCode::Unsupported,
            ForgeFailureCode::Unavailable,
        ] {
            assert_eq!(read_error(&failure(code)).code, "forgePanel/diff-failed");
            assert_eq!(read_error(&failure(code)).message, "why");
        }
    }

    #[test]
    fn review_error_maps_every_code() {
        assert_eq!(
            review_error(&failure(ForgeFailureCode::Stale)).code,
            "forgePanel/stale-head"
        );
        assert_eq!(
            review_error(&failure(ForgeFailureCode::Unsupported)).code,
            "forgePanel/review-unsupported"
        );
        for code in [
            ForgeFailureCode::NotFound,
            ForgeFailureCode::Unauthenticated,
            ForgeFailureCode::TooLarge,
            ForgeFailureCode::RateLimited,
            ForgeFailureCode::Unavailable,
        ] {
            assert_eq!(
                review_error(&failure(code)).code,
                "forgePanel/review-failed"
            );
        }
    }

    #[test]
    fn action_error_separates_stale_and_unknown() {
        let make = |code: ForgeActionFailureCode| ForgeActionFailure {
            code,
            message: "m".to_string(),
        };
        assert_eq!(
            action_error(&make(ForgeActionFailureCode::Stale)).code,
            "forgePanel/stale-head"
        );
        assert_eq!(
            action_error(&make(ForgeActionFailureCode::Unknown)).code,
            "forgePanel/action-unknown"
        );
        assert_eq!(
            action_error(&make(ForgeActionFailureCode::Failed)).code,
            "forgePanel/action-failed"
        );
        assert_eq!(
            action_error(&make(ForgeActionFailureCode::Unauthenticated)).code,
            "forgePanel/action-failed"
        );
    }

    #[test]
    fn diffing_error_maps_known_failures() {
        assert_eq!(
            diffing_error(&DiffError::FilterConfig("bad".into()))
                .unwrap()
                .code,
            "forgePanel/filter-config-failed"
        );
        assert_eq!(
            diffing_error(&DiffError::TooLarge("big".into()))
                .unwrap()
                .code,
            "forgePanel/diff-too-large"
        );
        assert_eq!(
            diffing_error(&DiffError::NoForkPoint).unwrap().code,
            "forgePanel/no-fork-point"
        );
        assert_eq!(
            diffing_error(&DiffError::BaseMissing("b".into()))
                .unwrap()
                .code,
            "forgePanel/base-missing"
        );
        assert!(diffing_error(&DiffError::Io("io".into())).is_none());
    }
}
