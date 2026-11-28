//! One-time Windows confirmation before hiding the application in the tray.

use std::fs;
use std::io;
use std::path::PathBuf;

/// Dialog copy and shell actions required by the notice. The returned response
/// index is the same `MessageBoxReturnValue.response` index as Electron.
pub trait DesktopBackgroundNoticeShell {
    fn show_info(&mut self, title: &str, message: &str, confirm: &str) -> Result<usize, String>;
    fn focus(&mut self);
}

/// Only an explicit acknowledgement permits the first hide; cancelled prompts remain eligible.
pub struct DesktopBackgroundNotice {
    marker_path: PathBuf,
    acknowledged: bool,
    pending: bool,
    disposed: bool,
}

pub enum BackgroundNoticeClose {
    Ignored,
    FocusPrompt,
    Hide,
    Prompt,
}

impl DesktopBackgroundNotice {
    pub fn new(marker_path: PathBuf) -> Self {
        Self {
            marker_path,
            acknowledged: false,
            pending: false,
            disposed: false,
        }
    }

    /// Request a hide. `Prompt` means the shell must call [`Self::confirm`] exactly once;
    /// repeated close requests while it is in flight focus the existing dialog.
    pub fn close(&mut self) -> BackgroundNoticeClose {
        if self.disposed {
            return BackgroundNoticeClose::Ignored;
        }
        if self.pending {
            return BackgroundNoticeClose::FocusPrompt;
        }
        if self.acknowledged || self.marker_path.is_file() {
            return BackgroundNoticeClose::Hide;
        }
        self.pending = true;
        BackgroundNoticeClose::Prompt
    }

    /// Complete the shell dialog. Returns `(hide, persistence_error)`; failure to persist
    /// never blocks the in-memory acknowledgement for this run, matching the oracle.
    pub fn confirm(&mut self, response: Option<usize>) -> (bool, io::Result<()>) {
        if !self.pending {
            return (false, Ok(()));
        }
        self.pending = false;
        if self.disposed || response != Some(0) {
            return (false, Ok(()));
        }
        self.acknowledged = true;
        let persisted = (|| {
            if let Some(parent) = self
                .marker_path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&self.marker_path, [])
        })();
        (true, persisted)
    }

    /// Record prompt completion after a dialog failure; no acknowledgement is written.
    pub fn prompt_failed(&mut self) {
        self.pending = false;
    }

    /// Ignore late dialog responses after application shutdown begins.
    pub fn dispose(&mut self) {
        self.disposed = true;
    }

    pub fn pending(&self) -> bool {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_acknowledgement_hides_and_persists() {
        let root = std::env::temp_dir().join(format!("dsh-bg-test-{}", std::process::id()));
        let marker = root.join("desktop/background-notice");
        let _ = fs::remove_dir_all(&root);
        let mut notice = DesktopBackgroundNotice::new(marker.clone());
        assert!(matches!(notice.close(), BackgroundNoticeClose::Prompt));
        assert!(matches!(notice.close(), BackgroundNoticeClose::FocusPrompt));
        assert_eq!(notice.confirm(Some(1)), (false, Ok(())));
        assert!(matches!(notice.close(), BackgroundNoticeClose::Prompt));
        assert!(notice.confirm(Some(0)).0);
        assert!(marker.is_file());
        assert!(matches!(notice.close(), BackgroundNoticeClose::Hide));
        let _ = fs::remove_dir_all(&root);
    }
}
