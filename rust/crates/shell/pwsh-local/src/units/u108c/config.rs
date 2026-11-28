use std::io;
use std::sync::{Arc, RwLock};

/// Largest delay Node schedules without clamping it to one millisecond.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
/// Default SIGTERM→SIGKILL grace period (the `graceMs` config).
pub const DEFAULT_GRACE_MS: f64 = 3_000.0;
/// Default per-stream spill cap (the `maxSpillBytes` config).
pub const DEFAULT_MAX_SPILL_BYTES: f64 = 64.0 * 1024.0 * 1024.0;
pub const DEFAULT_TIMEOUT_MS: f64 = 120_000.0;
pub const DEFAULT_MAX_TIMEOUT_MS: f64 = 600_000.0;
pub const DEFAULT_MAX_OUTPUT_BYTES: f64 = 64_000.0;

/// A live configuration cell matching cordis `Volatile<T>` reads. Clones share
/// the same cell, as plugin configuration does in the TypeScript runtime.
#[derive(Debug)]
pub struct Volatile<T>(Arc<RwLock<T>>);

impl<T> Clone for Volatile<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Volatile<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(RwLock::new(value)))
    }

    pub fn set(&self, value: T) {
        *self.0.write().expect("volatile configuration poisoned") = value;
    }
}

impl<T: Clone> Volatile<T> {
    pub fn get(&self) -> T {
        self.0
            .read()
            .expect("volatile configuration poisoned")
            .clone()
    }
}

/// Validated plugin configuration with live command budgets.
#[derive(Debug, Clone)]
pub struct Config {
    /// Default working directory for commands (default: process cwd).
    pub cwd: Volatile<Option<String>>,
    /// Default foreground timeout in milliseconds.
    pub timeout_ms: Volatile<f64>,
    /// Upper bound for per-call timeout overrides.
    pub max_timeout_ms: Volatile<f64>,
    /// Per-stream in-memory output cap; overflow spills to a private file.
    pub max_output_bytes: Volatile<f64>,
    /// Per-stream spill-file cap; larger streams retain only their memory tail.
    pub max_spill_bytes: Volatile<f64>,
    /// Grace period for kill escalation and inherited pipes.
    pub grace_ms: Volatile<f64>,
    /// Explicit pwsh executable; empty/absent uses platform resolution.
    pub pwsh_path: Volatile<Option<String>>,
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
            pwsh_path: Volatile::new(None),
        }
    }
}

pub fn positive_finite_error(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("pwsh-local: {name} must be a positive finite number"),
    )
}

pub fn assert_positive_finite(name: &str, value: f64) -> io::Result<()> {
    if !value.is_finite() || value <= 0.0 {
        return Err(positive_finite_error(name));
    }
    Ok(())
}

/// Reject a resolved section this executor could not run with. Validation is
/// repeated at the next command because volatile configuration can change
/// after plugin load.
pub fn assert_serviceable_pwsh_config(config: &Config) -> io::Result<()> {
    assert_positive_finite("timeoutMs", config.timeout_ms.get())?;
    assert_positive_finite("maxTimeoutMs", config.max_timeout_ms.get())?;
    assert_positive_finite("maxOutputBytes", config.max_output_bytes.get())?;
    assert_positive_finite("maxSpillBytes", config.max_spill_bytes.get())?;
    assert_positive_finite("graceMs", config.grace_ms.get())?;
    if config.grace_ms.get() > MAX_TIMER_DELAY_MS as f64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("pwsh-local: graceMs must be no greater than {MAX_TIMER_DELAY_MS}"),
        ));
    }
    Ok(())
}

/// Validate a caller timeout override, apply the executor default, and cap the
/// result exactly as `clampTimeout` does in the TypeScript timeout library.
pub fn clamp_timeout(
    requested: Option<f64>,
    default: f64,
    maximum: f64,
    name: &str,
) -> io::Result<f64> {
    if let Some(value) = requested {
        if !value.is_finite() || value <= 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name} must be a positive finite number"),
            ));
        }
    }
    Ok(requested.unwrap_or(default).min(maximum))
}

pub fn duration_from_ms(milliseconds: f64) -> io::Result<std::time::Duration> {
    if !milliseconds.is_finite() || milliseconds <= 0.0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "duration milliseconds must be a positive finite number",
        ));
    }
    std::time::Duration::try_from_secs_f64(milliseconds / 1000.0).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("duration milliseconds are not representable: {error}"),
        )
    })
}

pub fn byte_limit(value: f64) -> usize {
    // Byte counts are integral in every product path. The cast is saturating
    // in Rust; the validation boundary has already rejected non-positive and
    // non-finite inputs.
    value as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_names_every_unserviceable_field() {
        let config = Config::default();
        assert_serviceable_pwsh_config(&config).unwrap();
        for field in [
            "timeoutMs",
            "maxTimeoutMs",
            "maxOutputBytes",
            "maxSpillBytes",
            "graceMs",
        ] {
            let config = Config::default();
            match field {
                "timeoutMs" => config.timeout_ms.set(f64::NAN),
                "maxTimeoutMs" => config.max_timeout_ms.set(f64::NAN),
                "maxOutputBytes" => config.max_output_bytes.set(f64::NAN),
                "maxSpillBytes" => config.max_spill_bytes.set(f64::NAN),
                _ => config.grace_ms.set(f64::NAN),
            }
            assert!(
                assert_serviceable_pwsh_config(&config)
                    .unwrap_err()
                    .to_string()
                    .contains(field)
            );
        }
        let config = Config::default();
        config.timeout_ms.set(f64::NAN);
        assert!(
            assert_serviceable_pwsh_config(&config)
                .unwrap_err()
                .to_string()
                .contains("timeoutMs")
        );
        let config = Config::default();
        config.grace_ms.set(MAX_TIMER_DELAY_MS as f64 + 1.0);
        assert!(
            assert_serviceable_pwsh_config(&config)
                .unwrap_err()
                .to_string()
                .contains("graceMs must be no greater")
        );
        assert!(byte_limit(1.9) == 1);
    }

    #[test]
    fn timeout_clamp_validates_only_explicit_bad_values() {
        assert_eq!(clamp_timeout(None, 10.0, 20.0, "x").unwrap(), 10.0);
        assert_eq!(clamp_timeout(Some(30.0), 10.0, 20.0, "x").unwrap(), 20.0);
        assert!(clamp_timeout(Some(0.0), 10.0, 20.0, "x").is_err());
        assert!(clamp_timeout(Some(f64::NAN), 10.0, 20.0, "x").is_err());
    }
}
