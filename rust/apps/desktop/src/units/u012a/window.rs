use dsh_host::supervisor::QuitInspection;
use std::{fs, io, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitPrompt {
    ActiveTasks,
    ScheduledTasks,
    ActiveAndScheduledTasks,
}

impl QuitPrompt {
    pub fn locale_key(self) -> &'static str {
        match self {
            Self::ActiveTasks => "quitActiveTasks",
            Self::ScheduledTasks => "quitScheduledTasks",
            Self::ActiveAndScheduledTasks => "quitActiveAndScheduledTasks",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inspection {
    NoHost,
    Unknown,
    Known { active: bool, scheduled: bool },
}

impl From<QuitInspection> for Inspection {
    fn from(value: QuitInspection) -> Self {
        Self::Known {
            active: value.active_tasks,
            scheduled: value.scheduled_tasks,
        }
    }
}

pub fn quit_prompt(inspection: Inspection) -> Option<QuitPrompt> {
    match inspection {
        Inspection::Unknown
        | Inspection::Known {
            active: true,
            scheduled: false,
        } => Some(QuitPrompt::ActiveTasks),
        Inspection::Known {
            active: false,
            scheduled: true,
        } => Some(QuitPrompt::ScheduledTasks),
        Inspection::Known {
            active: true,
            scheduled: true,
        } => Some(QuitPrompt::ActiveAndScheduledTasks),
        Inspection::NoHost
        | Inspection::Known {
            active: false,
            scheduled: false,
        } => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decision(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuitRequest {
    Inspect(Decision),
    Join,
    FocusDialog,
    Shutdown,
    Ignore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuitResponse {
    Show(Decision, QuitPrompt),
    Shutdown,
    Ignore,
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
enum QuitState {
    #[default]
    Idle,
    Inspecting(Decision),
    Confirming(Decision),
    Quitting,
}

/// Main-thread decision state. A session-ending request invalidates every pending
/// inspection or dialog result and immediately authorizes shutdown.
#[derive(Default)]
pub struct QuitConfirmation {
    next: u64,
    state: QuitState,
}

impl QuitConfirmation {
    pub fn request(&mut self, bypass: bool) -> QuitRequest {
        if self.state == QuitState::Quitting {
            return QuitRequest::Ignore;
        }
        if bypass {
            self.state = QuitState::Quitting;
            return QuitRequest::Shutdown;
        }
        match self.state {
            QuitState::Inspecting(_) => QuitRequest::Join,
            QuitState::Confirming(_) => QuitRequest::FocusDialog,
            QuitState::Idle => {
                self.next = self.next.checked_add(1).expect("quit ticket exhausted");
                let ticket = Decision(self.next);
                self.state = QuitState::Inspecting(ticket);
                QuitRequest::Inspect(ticket)
            }
            QuitState::Quitting => QuitRequest::Ignore,
        }
    }

    pub fn inspected(&mut self, ticket: Decision, inspection: Inspection) -> QuitResponse {
        if self.state != QuitState::Inspecting(ticket) {
            return QuitResponse::Ignore;
        }
        if let Some(prompt) = quit_prompt(inspection) {
            self.state = QuitState::Confirming(ticket);
            QuitResponse::Show(ticket, prompt)
        } else {
            self.state = QuitState::Quitting;
            QuitResponse::Shutdown
        }
    }

    pub fn answered(&mut self, ticket: Decision, approved: bool) -> QuitResponse {
        if self.state != QuitState::Confirming(ticket) {
            return QuitResponse::Ignore;
        }
        if approved {
            self.state = QuitState::Quitting;
            QuitResponse::Shutdown
        } else {
            self.state = QuitState::Idle;
            QuitResponse::Ignore
        }
    }

    pub fn quitting(&self) -> bool {
        self.state == QuitState::Quitting
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseRequest {
    Hide,
    ShowBackgroundNotice(Decision),
    FocusBackgroundNotice,
    AllowClose,
    Ignore,
}

/// Owns the one-time Windows close-to-tray acknowledgement for a shell instance.
pub struct BackgroundNotice {
    marker: PathBuf,
    windows: bool,
    acknowledged: bool,
    next: u64,
    pending: Option<Decision>,
    disposed: bool,
}

impl BackgroundNotice {
    pub fn new(marker_path: PathBuf, windows: bool) -> Self {
        Self {
            marker: marker_path,
            windows,
            acknowledged: false,
            next: 0,
            pending: None,
            disposed: false,
        }
    }

    pub fn close(&mut self, quitting: bool) -> CloseRequest {
        if quitting {
            return CloseRequest::AllowClose;
        }
        if self.disposed {
            return CloseRequest::Ignore;
        }
        if !self.windows || self.acknowledged || self.marker.is_file() {
            return CloseRequest::Hide;
        }
        if self.pending.is_some() {
            return CloseRequest::FocusBackgroundNotice;
        }
        self.next = self.next.checked_add(1).expect("close ticket exhausted");
        let ticket = Decision(self.next);
        self.pending = Some(ticket);
        CloseRequest::ShowBackgroundNotice(ticket)
    }

    /// Marker persistence failure is reported independently of the in-memory acknowledgement.
    pub fn answered(&mut self, ticket: Decision, approved: bool) -> (CloseRequest, io::Result<()>) {
        if self.disposed || self.pending != Some(ticket) {
            return (CloseRequest::Ignore, Ok(()));
        }
        self.pending = None;
        if !approved {
            return (CloseRequest::Ignore, Ok(()));
        }
        self.acknowledged = true;
        let persisted = (|| {
            if let Some(parent) = self
                .marker
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
            {
                fs::create_dir_all(parent)?;
            }
            fs::write(&self.marker, [])
        })();
        (CloseRequest::Hide, persisted)
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_end_invalidates_open_quit_and_close_decisions() {
        let mut confirmation = QuitConfirmation::default();
        let QuitRequest::Inspect(ticket) = confirmation.request(false) else {
            panic!("expected inspection")
        };
        assert_eq!(confirmation.request(false), QuitRequest::Join);
        assert_eq!(
            confirmation.inspected(ticket, Inspection::Unknown),
            QuitResponse::Show(ticket, QuitPrompt::ActiveTasks)
        );
        assert_eq!(confirmation.request(false), QuitRequest::FocusDialog);
        assert_eq!(confirmation.request(true), QuitRequest::Shutdown);
        assert_eq!(confirmation.answered(ticket, true), QuitResponse::Ignore);
        let mut notice = BackgroundNotice::new(PathBuf::from("unused-background-marker"), true);
        let CloseRequest::ShowBackgroundNotice(ticket) = notice.close(false) else {
            panic!("expected notice")
        };
        notice.dispose();
        assert_eq!(notice.answered(ticket, true).0, CloseRequest::Ignore);
        assert_eq!(
            notice.close(confirmation.quitting()),
            CloseRequest::AllowClose
        );
    }
}
