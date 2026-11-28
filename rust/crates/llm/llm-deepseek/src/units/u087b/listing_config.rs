//! `/models` listing timing validation.

use serde::{Deserialize, Serialize};

pub const DEFAULT_MODELS_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_MODELS_MAX_AGE_MS: u64 = 600_000;
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelListingConfig {
    pub models_timeout_ms: u64,
    pub models_max_age_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ModelListingOptions {
    #[serde(skip_serializing_if = "Option::is_none", rename = "modelsTimeoutMs")]
    pub models_timeout_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "modelsMaxAgeMs")]
    pub models_max_age_ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct ListingTiming {
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: f64,
    #[serde(rename = "maxAgeMs")]
    pub max_age_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ListingSettings {
    #[serde(flatten)]
    pub timing: ListingTiming,
    pub url: String,
}

impl ListingSettings {
    pub fn new(timeout_ms: f64, max_age_ms: u64, url: impl Into<String>) -> Self {
        Self {
            timing: ListingTiming {
                timeout_ms,
                max_age_ms,
            },
            url: url.into(),
        }
    }
    pub fn timeout_ms(&self) -> f64 {
        self.timing.timeout_ms
    }
    pub fn max_age_ms(&self) -> u64 {
        self.timing.max_age_ms
    }
}

/// Validate listing timing with the same schema bounds as the TypeScript plugin.
pub fn resolve_listing_timing(
    options: &ModelListingOptions,
    owner: &str,
) -> Result<ListingTiming, String> {
    let timeout = options
        .models_timeout_ms
        .unwrap_or(DEFAULT_MODELS_TIMEOUT_MS as f64);
    let max_age = options
        .models_max_age_ms
        .unwrap_or(DEFAULT_MODELS_MAX_AGE_MS as f64);
    if !timeout.is_finite() || timeout <= 0.0 || timeout > MAX_TIMER_DELAY_MS as f64 {
        return Err(format!(
            "{owner}: modelsTimeoutMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
        ));
    }
    if !max_age.is_finite()
        || max_age.fract() != 0.0
        || max_age < 0.0
        || max_age > MAX_SAFE_INTEGER as f64
    {
        return Err(format!(
            "{owner}: modelsMaxAgeMs must be a non-negative safe integer"
        ));
    }
    Ok(ListingTiming {
        timeout_ms: timeout,
        max_age_ms: max_age as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_timing_bounds() {
        assert_eq!(
            resolve_listing_timing(&ModelListingOptions::default(), "owner").unwrap(),
            ListingTiming {
                timeout_ms: 5_000.0,
                max_age_ms: 600_000
            }
        );
        assert!(
            resolve_listing_timing(
                &ModelListingOptions {
                    models_timeout_ms: Some(0.0),
                    models_max_age_ms: None
                },
                "owner"
            )
            .unwrap_err()
            .contains("modelsTimeoutMs")
        );
        assert!(
            resolve_listing_timing(
                &ModelListingOptions {
                    models_timeout_ms: None,
                    models_max_age_ms: Some(1.5)
                },
                "owner"
            )
            .unwrap_err()
            .contains("modelsMaxAgeMs")
        );
    }
}
