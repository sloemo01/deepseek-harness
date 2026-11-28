use std::fmt;
use std::io;
use std::sync::{Arc, RwLock};

/// Largest millisecond delay Node-compatible timer semantics can represent.
pub const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;
/// Default SIGTERM to SIGKILL grace period.
pub const DEFAULT_GRACE_MS: f64 = 3_000.0;
/// Default per-stream spill cap.
pub const DEFAULT_MAX_SPILL_BYTES: f64 = 64.0 * 1024.0 * 1024.0;
/// Default foreground timeout.
pub const DEFAULT_TIMEOUT_MS: f64 = 120_000.0;
/// Default cap for per-call timeout overrides.
pub const DEFAULT_MAX_TIMEOUT_MS: f64 = 600_000.0;
/// Default per-stream in-memory output cap.
pub const DEFAULT_MAX_OUTPUT_BYTES: f64 = 64_000.0;

/// Cloneable live configuration cell. Clones share the same value, matching
/// the volatile configuration semantics of the TypeScript plugin host.
pub struct Volatile<T> {
    value: Arc<RwLock<T>>,
}

impl<T> Volatile<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
        }
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.value.read().expect("volatile config poisoned").clone()
    }

    pub fn set(&self, value: T) {
        *self.value.write().expect("volatile config poisoned") = value;
    }
}

impl<T> Clone for Volatile<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
        }
    }
}

impl<T: fmt::Debug + Clone> fmt::Debug for Volatile<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Volatile").field(&self.get()).finish()
    }
}

/// Live executor configuration. Numeric fields stay floating point so a
/// stored NaN, infinity, zero, or negative value can be rejected at the next
/// command exactly as the JavaScript implementation does.
#[derive(Clone, Debug)]
pub struct Config {
    pub cwd: Volatile<Option<String>>,
    pub timeout_ms: Volatile<f64>,
    pub max_timeout_ms: Volatile<f64>,
    pub max_output_bytes: Volatile<f64>,
    pub max_spill_bytes: Volatile<f64>,
    pub grace_ms: Volatile<f64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cwd: Volatile::new(None),
            timeout_ms: Volatile::new(DEFAULT_TIMEOUT_MS),
            max_timeout_ms: Volatile::new(DEFAULT_MAX_TIMEOUT_MS),
            max_output_bytes: Volatile::new(DEFAULT_MAX_OUTPUT_BYTES),
            max_spill_bytes: Volatile::new(DEFAULT_MAX_SPILL_BYTES),
            grace_ms: Volatile::new(DEFAULT_GRACE_MS),
        }
    }
}

/// Stable cloneable error used by validation and infrastructure-failure
/// projections. Validation failures keep the exact oracle message text.
#[derive(Debug, Clone)]
pub struct BashError {
    message: String,
    io_kind: Option<io::ErrorKind>,
}

pub(crate) fn errno_code(error: &io::Error) -> Option<&'static str> {
    error.raw_os_error().and_then(|errno| match errno {
        1 => Some("EPERM"),
        2 => Some("ENOENT"),
        3 => Some("ESRCH"),
        4 => Some("EINTR"),
        5 => Some("EIO"),
        6 => Some("ENXIO"),
        7 => Some("E2BIG"),
        8 => Some("ENOEXEC"),
        9 => Some("EBADF"),
        11 => Some("EAGAIN"),
        12 => Some("ENOMEM"),
        13 => Some("EACCES"),
        17 => Some("EEXIST"),
        20 => Some("ENOTDIR"),
        21 => Some("EISDIR"),
        22 => Some("EINVAL"),
        24 => Some("EMFILE"),
        28 => Some("ENOSPC"),
        30 => Some("EROFS"),
        36 => Some("ENAMETOOLONG"),
        40 => Some("ELOOP"),
        _ => None,
    })
}

impl BashError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            io_kind: None,
        }
    }

    pub fn io(error: &io::Error) -> Self {
        let code = errno_code(error);
        let message = match code {
            Some(code) => format!("Error: {code}: {error}"),
            None => format!("Error: {error}"),
        };
        Self {
            message,
            io_kind: Some(error.kind()),
        }
    }

    pub(crate) fn io_with_message(error: &io::Error, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            io_kind: Some(error.kind()),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        self.io_kind
    }
}

impl fmt::Display for BashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BashError {}

pub fn assert_positive_finite(name: &str, value: f64) -> Result<(), BashError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(BashError::new(format!(
            "bash-local: {name} must be a positive finite number"
        )));
    }
    Ok(())
}

/// Validate the live values this executor can use for its next command.
pub fn assert_serviceable_bash_config(config: &Config) -> Result<(), BashError> {
    assert_positive_finite("timeoutMs", config.timeout_ms.get())?;
    assert_positive_finite("maxTimeoutMs", config.max_timeout_ms.get())?;
    assert_positive_finite("maxOutputBytes", config.max_output_bytes.get())?;
    assert_positive_finite("maxSpillBytes", config.max_spill_bytes.get())?;
    assert_positive_finite("graceMs", config.grace_ms.get())?;
    if config.grace_ms.get() > MAX_TIMER_DELAY_MS {
        return Err(BashError::new(format!(
            "bash-local: graceMs must be no greater than {}",
            MAX_TIMER_DELAY_MS as u64
        )));
    }
    Ok(())
}

/// Validate an optional caller timeout and apply the backend default and cap.
pub fn clamp_timeout(
    requested: Option<f64>,
    default: f64,
    max: f64,
    name: &str,
) -> Result<f64, BashError> {
    if let Some(value) = requested
        && (!value.is_finite() || value <= 0.0)
    {
        return Err(BashError::new(format!(
            "{name} must be a positive finite number"
        )));
    }
    Ok(requested.unwrap_or(default).min(max))
}

pub fn duration_from_ms(ms: f64) -> std::time::Duration {
    if !ms.is_finite() || ms <= 0.0 {
        return std::time::Duration::ZERO;
    }
    let seconds = ms / 1000.0;
    if seconds >= u64::MAX as f64 {
        return std::time::Duration::MAX;
    }
    std::time::Duration::from_secs_f64(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_rejects_unserviceable_values_with_field_names() {
        let config = Config::default();
        config.timeout_ms.set(0.0);
        assert!(
            assert_serviceable_bash_config(&config)
                .unwrap_err()
                .message()
                .contains("timeoutMs")
        );
        config.timeout_ms.set(5.0);
        config.grace_ms.set(MAX_TIMER_DELAY_MS + 1.0);
        assert!(
            assert_serviceable_bash_config(&config)
                .unwrap_err()
                .message()
                .contains("graceMs must be no greater")
        );
    }

    #[test]
    fn live_config_clones_share_values() {
        let config = Config::default();
        let clone = config.clone();
        config.timeout_ms.set(7.0);
        assert_eq!(clone.timeout_ms.get(), 7.0);
    }
}
