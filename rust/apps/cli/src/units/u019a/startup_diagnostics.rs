//! Private startup diagnostic reports with concise terminal output.

use std::fs;
use std::path::PathBuf;

use dsh_prelude::chrono::{SecondsFormat, Utc};

/// Launcher-owned context; no environment or plugin configuration is collected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupDiagnosticContext {
    pub home: PathBuf,
    pub version: String,
    pub profile: String,
}

fn sanitize_timestamp(timestamp: &str) -> String {
    timestamp.replace(':', "-")
}

/// Render the complete private report. The warning is part of the file because
/// plugin error text can contain configuration or credential values.
pub fn render_startup_report(
    error_debug: &str,
    context: &StartupDiagnosticContext,
    timestamp: &str,
    platform: &str,
    arch: &str,
) -> String {
    format!(
        "WARNING: Raw diagnostics may contain configuration or credential values from plugin errors. Review before sharing.\n\n{{\n  timestamp: '{}',\n  dshVersion: '{}',\n  platform: '{}',\n  arch: '{}',\n  profile: '{}',\n  error: {}\n}}\n",
        timestamp,
        context.version.replace('\'', "\\'"),
        platform.replace('\'', "\\'"),
        arch.replace('\'', "\\'"),
        context.profile.replace('\'', "\\'"),
        error_debug
    )
}

/// Outcome of trying to persist a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticWriteOutcome {
    Saved(PathBuf),
    Failed(String),
}

/// Save the private uniquely named report under `$DSH_HOME/logs` using a
/// create-exclusive `0600` file. The directory is created `0700`.
pub fn save_startup_report(
    report: &str,
    context: &StartupDiagnosticContext,
    timestamp: &str,
) -> DiagnosticWriteOutcome {
    let log_dir = context.home.join("logs");
    if let Err(error) = fs::create_dir_all(&log_dir) {
        return DiagnosticWriteOutcome::Failed(error.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&log_dir, fs::Permissions::from_mode(0o700));
    }
    let path = log_dir.join(format!(
        "startup-{}-{}.log",
        sanitize_timestamp(timestamp),
        dsh_prelude::uuid::Uuid::new_v4()
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path).and_then(|mut file| {
        use std::io::Write;
        file.write_all(report.as_bytes())
    }) {
        Ok(()) => DiagnosticWriteOutcome::Saved(path),
        Err(error) => DiagnosticWriteOutcome::Failed(error.to_string()),
    }
}

/// Structured output the terminal adapter prints in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupFailureOutput {
    pub summary: String,
    pub followup: String,
}

/// Print-summary/save-report decision and exact followup text.
pub fn report_startup_failure(
    error_message: &str,
    error_debug: &str,
    context: &StartupDiagnosticContext,
) -> StartupFailureOutput {
    let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let report = render_startup_report(
        error_debug,
        context,
        &timestamp,
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    let followup = match save_startup_report(&report, context, &timestamp) {
        DiagnosticWriteOutcome::Saved(path) => format!("\nFull diagnostics: {}\n", path.display()),
        DiagnosticWriteOutcome::Failed(error) => format!(
            "\ndsh: warning: could not write startup diagnostics: {error}\nFull diagnostics:\n{report}"
        ),
    };
    StartupFailureOutput {
        summary: format!("{error_message}\n"),
        followup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_carries_redaction_warning() {
        let context = StartupDiagnosticContext {
            home: PathBuf::from("/tmp/home"),
            version: "1".into(),
            profile: "web".into(),
        };
        let report = render_startup_report("Error: secret", &context, "now", "macos", "arm64");
        assert!(report.starts_with("WARNING: Raw diagnostics"));
        assert!(report.contains("profile: 'web'"));
    }
}
