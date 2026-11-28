//! electron-updater adapter semantics retained for the native updater integration.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// In-memory private updater fields that must be retired after checks/downloads settle.
#[derive(Default)]
pub struct DesktopUpdaterDiscardState {
    pub update_info_and_provider_present: bool,
    pub server_listening: bool,
    pub server_present: bool,
    pub squirrel_downloaded_update: bool,
    pub pending_cache_directory: Option<PathBuf>,
    pub helper_file_present: bool,
    pub helper_package_file_present: bool,
    pub helper_version_info_present: bool,
    pub helper_file_info_present: bool,
    pub helper_downloaded_file_info_present: bool,
}

#[derive(Debug)]
pub enum DiscardDesktopUpdateError {
    AlreadyStaged,
    Io(io::Error),
}

impl std::fmt::Display for DiscardDesktopUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyStaged => {
                f.write_str("desktop update: native installation already staged")
            }
            Self::Io(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for DiscardDesktopUpdateError {}

/// Retire the library's pending target and delete every entry in its pending cache.
/// Residual filesystem failures are reported to the caller in removal order; memory
/// is always cleared first, matching the oracle's failure containment.
pub fn discard_desktop_update_state(
    state: &mut DesktopUpdaterDiscardState,
) -> Result<Vec<(PathBuf, io::Error)>, DiscardDesktopUpdateError> {
    if state.squirrel_downloaded_update {
        return Err(DiscardDesktopUpdateError::AlreadyStaged);
    }
    state.server_listening = false;
    state.server_present = false;
    state.update_info_and_provider_present = false;
    state.helper_file_present = false;
    state.helper_package_file_present = false;
    state.helper_version_info_present = false;
    state.helper_file_info_present = false;
    state.helper_downloaded_file_info_present = false;
    let mut failures = Vec::new();
    let Some(directory) = state.pending_cache_directory.clone() else {
        return Ok(failures);
    };
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(failures),
        Err(error) => {
            failures.push((directory, error));
            return Ok(failures);
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let result = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = result {
            failures.push((path, error));
        }
    }
    Ok(failures)
}

/// Validate the updater idle timeout. This is a silence deadline, not a total download deadline.
pub fn validate_update_http_idle_timeout(milliseconds: u64) -> Result<Duration, String> {
    if (1_000..=2_147_483_647).contains(&milliseconds) {
        Ok(Duration::from_millis(milliseconds))
    } else {
        Err(
            "desktop update: HTTP idle timeout must be an integer from 1000 through 2147483647"
                .into(),
        )
    }
}

/// Timer transitions in the Electron timeout adapter. They are exposed as a small
/// state machine so the native HTTP client reproduces the same event ordering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateHttpTimeoutEvent {
    Refresh,
    Response,
    Data,
    End,
    Abort,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateHttpTimeoutAction {
    Arm,
    Disarm,
    RejectTimedOutAndAbort,
}

pub fn update_http_timeout_transition(event: UpdateHttpTimeoutEvent) -> UpdateHttpTimeoutAction {
    match event {
        UpdateHttpTimeoutEvent::Refresh
        | UpdateHttpTimeoutEvent::Response
        | UpdateHttpTimeoutEvent::Data => UpdateHttpTimeoutAction::Arm,
        UpdateHttpTimeoutEvent::End
        | UpdateHttpTimeoutEvent::Abort
        | UpdateHttpTimeoutEvent::Error => UpdateHttpTimeoutAction::Disarm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_validation_bounds_exact() {
        assert!(validate_update_http_idle_timeout(999).is_err());
        assert_eq!(
            validate_update_http_idle_timeout(1000).unwrap(),
            Duration::from_millis(1000)
        );
        assert!(validate_update_http_idle_timeout(2_147_483_647).is_ok());
        assert!(validate_update_http_idle_timeout(2_147_483_648).is_err());
    }

    #[test]
    fn staged_native_install_refuses_discard() {
        let mut state = DesktopUpdaterDiscardState {
            squirrel_downloaded_update: true,
            ..Default::default()
        };
        assert!(matches!(
            discard_desktop_update_state(&mut state),
            Err(DiscardDesktopUpdateError::AlreadyStaged)
        ));
    }
}
