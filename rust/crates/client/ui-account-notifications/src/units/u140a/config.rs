//! Host entry configuration for account notifications.

use dsh_ui_prelude::serde_json::Value;

use super::lifecycle::{ABSENT_POLL_INTERVAL_MS, MAX_POLL_INTERVAL_MS};

/// Validated account-notification plugin configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountNotificationsConfig {
    /// Initial query delay in milliseconds, replaced by each successful server response.
    pub notification_poll_interval_ms: u64,
}

impl Default for AccountNotificationsConfig {
    fn default() -> Self {
        Self {
            notification_poll_interval_ms: ABSENT_POLL_INTERVAL_MS,
        }
    }
}

/// Configuration validation failure corresponding to the Host schema.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub field: &'static str,
    pub expected: &'static str,
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} must be {}", self.field, self.expected)
    }
}

impl std::error::Error for ConfigError {}

/// Validate the Host entry object. The schema accepts integers from 1 through
/// the browser timer limit and defaults an absent value to ten minutes.
pub fn validate_config(value: &Value) -> Result<AccountNotificationsConfig, ConfigError> {
    let Some(raw) = value.get("notificationPollIntervalMs") else {
        return Ok(AccountNotificationsConfig::default());
    };
    let interval = raw.as_u64().ok_or_else(|| ConfigError {
        field: "notificationPollIntervalMs",
        expected: "an integer from 1 through 2147483647",
    })?;
    validate_poll_interval(interval)?;
    Ok(AccountNotificationsConfig {
        notification_poll_interval_ms: interval,
    })
}

/// Validate one volatile interval update.
pub fn validate_poll_interval(value: u64) -> Result<u64, ConfigError> {
    if (1..=MAX_POLL_INTERVAL_MS).contains(&value) {
        Ok(value)
    } else {
        Err(ConfigError {
            field: "notificationPollIntervalMs",
            expected: "an integer from 1 through 2147483647",
        })
    }
}

/// The Host entry intentionally registers no behavior; validation happens before launch.
pub fn apply_host(_config: AccountNotificationsConfig) {}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn config_defaults_and_bounds_match_the_host_schema() {
        assert_eq!(
            validate_config(&json!({}))
                .unwrap()
                .notification_poll_interval_ms,
            600_000
        );
        assert_eq!(
            validate_config(&json!({"notificationPollIntervalMs": 2_147_483_647u64}))
                .unwrap()
                .notification_poll_interval_ms,
            2_147_483_647
        );
        for value in [0, 2_147_483_648u64] {
            assert!(validate_config(&json!({"notificationPollIntervalMs": value})).is_err());
        }
        assert!(validate_config(&json!({"notificationPollIntervalMs": 1.5})).is_err());
        assert!(validate_config(&json!({"notificationPollIntervalMs": -1})).is_err());
    }
}
