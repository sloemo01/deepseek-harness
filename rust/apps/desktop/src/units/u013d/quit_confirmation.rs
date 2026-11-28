//! Native quit confirmation; quitting proceeds silently only when the Host reports nothing to interrupt.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

use dsh_host::supervisor::QuitInspection;
use dsh_prelude::{anyhow::Result, async_trait, futures::FutureExt, tokio::task::JoinHandle};

use super::locale_facade::DesktopLocale;

/// Locale key of the explanation shown before quitting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopQuitPrompt {
    ActiveTasks,
    ScheduledTasks,
    ActiveAndScheduledTasks,
}

impl DesktopQuitPrompt {
    pub fn locale_key(self) -> &'static str {
        match self {
            Self::ActiveTasks => "quitActiveTasks",
            Self::ScheduledTasks => "quitScheduledTasks",
            Self::ActiveAndScheduledTasks => "quitActiveAndScheduledTasks",
        }
    }
}

/// Choose confirmation copy for one inspection result. Unknown state warns about
/// running tasks rather than quitting silently.
pub fn resolve_desktop_quit_prompt(
    inspection: Option<QuitInspection>,
) -> Option<DesktopQuitPrompt> {
    match inspection {
        None => Some(DesktopQuitPrompt::ActiveTasks),
        Some(QuitInspection {
            active_tasks: true,
            scheduled_tasks: true,
        }) => Some(DesktopQuitPrompt::ActiveAndScheduledTasks),
        Some(QuitInspection {
            active_tasks: true,
            scheduled_tasks: false,
        }) => Some(DesktopQuitPrompt::ActiveTasks),
        Some(QuitInspection {
            active_tasks: false,
            scheduled_tasks: true,
        }) => Some(DesktopQuitPrompt::ScheduledTasks),
        Some(QuitInspection {
            active_tasks: false,
            scheduled_tasks: false,
        }) => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuitMessageBoxOptions {
    pub kind: &'static str,
    pub title: String,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<String>,
    pub default_id: usize,
    pub cancel_id: usize,
    pub no_link: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuitMessageBoxResult {
    pub response: usize,
}

/// Main-process collaborators of the confirmation.
#[async_trait]
pub trait DesktopQuitConfirmationOperations: Send + Sync {
    fn locale(&self) -> DesktopLocale;
    /// `None` while no Host is ready, when nothing can be running and quit proceeds.
    async fn inspect(&self) -> Option<Result<QuitInspection>>;
    async fn show(&self, options: QuitMessageBoxOptions) -> Result<QuitMessageBoxResult>;
    fn focus(&self);
    fn platform(&self) -> &'static str {
        std::env::consts::OS
    }
    /// Windows task dialogs can receive an application icon; the native GPUI
    /// integration owns that image and this behavior-neutral seam only reports presence.
    fn has_icon(&self) -> bool {
        false
    }
}

type SharedDecision = futures::future::Shared<Pin<Box<dyn Future<Output = bool> + Send>>>;

struct QuitState {
    pending: Option<(u64, SharedDecision)>,
    generation: u64,
    disposed: bool,
}

/// One quit decision at a time; repeated quit requests join the open confirmation.
pub struct DesktopQuitConfirmation {
    operations: Arc<dyn DesktopQuitConfirmationOperations>,
    state: Arc<Mutex<QuitState>>,
}

impl DesktopQuitConfirmation {
    pub fn new(operations: Arc<dyn DesktopQuitConfirmationOperations>) -> Arc<Self> {
        Arc::new(Self {
            operations,
            state: Arc::new(Mutex::new(QuitState {
                pending: None,
                generation: 0,
                disposed: false,
            })),
        })
    }

    /// Decide whether quit may proceed. Approval never re-inspects.
    pub fn confirm(self: &Arc<Self>) -> SharedDecision {
        {
            let state = self.state.lock().expect("quit confirmation poisoned");
            if state.disposed {
                return async { false }.boxed().shared();
            }
            if let Some((_, pending)) = &state.pending {
                self.operations.focus();
                return pending.clone();
            }
        }
        let generation = {
            let mut state = self.state.lock().expect("quit confirmation poisoned");
            state.generation += 1;
            state.generation
        };
        let operations = Arc::clone(&self.operations);
        let state_ref = Arc::clone(&self.state);
        let task: JoinHandle<bool> = dsh_prelude::tokio::spawn(async move {
            let result = decide_quit(operations, state_ref.clone()).await;
            if let Ok(mut state) = state_ref.lock() {
                if state.generation == generation {
                    state.pending = None;
                }
            }
            result
        });
        let shared = async move { task.await.unwrap_or(false) }.boxed().shared();
        self.state
            .lock()
            .expect("quit confirmation poisoned")
            .pending = Some((generation, shared.clone()));
        shared
    }

    /// A bypassing quit resolves pending and later decisions to false.
    pub fn dispose(&self) {
        self.state
            .lock()
            .expect("quit confirmation poisoned")
            .disposed = true;
    }
}

fn disposed(state: &Arc<Mutex<QuitState>>) -> bool {
    state.lock().expect("quit confirmation poisoned").disposed
}

async fn decide_quit(
    operations: Arc<dyn DesktopQuitConfirmationOperations>,
    state: Arc<Mutex<QuitState>>,
) -> bool {
    let Some(inspection) = operations.inspect().await else {
        return true;
    };
    let inspection = match inspection {
        Ok(inspection) => Some(inspection),
        Err(error) => {
            dsh_prelude::tracing::warn!(%error, "desktop quit: task inspection unavailable");
            None
        }
    };
    let Some(prompt) = resolve_desktop_quit_prompt(inspection) else {
        return true;
    };
    if disposed(&state) {
        return false;
    }
    let locale = operations.locale();
    let messages = locale.messages;
    let windows = operations.platform() == "windows" || operations.platform() == "win32";
    let detail = match prompt {
        DesktopQuitPrompt::ActiveTasks => messages.quit_active_tasks,
        DesktopQuitPrompt::ScheduledTasks => messages.quit_scheduled_tasks,
        DesktopQuitPrompt::ActiveAndScheduledTasks => messages.quit_active_and_scheduled_tasks,
    };
    let result = operations
        .show(QuitMessageBoxOptions {
            kind: if windows { "none" } else { "warning" },
            title: messages.about_product,
            message: messages.quit_title,
            detail,
            buttons: vec![messages.quit, messages.cancel],
            default_id: 0,
            cancel_id: 1,
            no_link: true,
        })
        .await;
    if disposed(&state) {
        return false;
    }
    result.is_ok_and(|result| result.response == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_prompt_copy() {
        assert_eq!(
            resolve_desktop_quit_prompt(None),
            Some(DesktopQuitPrompt::ActiveTasks)
        );
        assert_eq!(
            resolve_desktop_quit_prompt(Some(QuitInspection {
                active_tasks: true,
                scheduled_tasks: true
            })),
            Some(DesktopQuitPrompt::ActiveAndScheduledTasks)
        );
        assert_eq!(
            resolve_desktop_quit_prompt(Some(QuitInspection {
                active_tasks: false,
                scheduled_tasks: true
            })),
            Some(DesktopQuitPrompt::ScheduledTasks)
        );
        assert_eq!(
            resolve_desktop_quit_prompt(Some(QuitInspection {
                active_tasks: false,
                scheduled_tasks: false
            })),
            None
        );
    }
}
