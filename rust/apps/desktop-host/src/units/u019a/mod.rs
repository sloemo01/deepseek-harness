//! Desktop Host control requests and update-time admission.

mod control_loop;
pub use control_loop::{read_message, serve_control};

use dsh_host::{
    control::{DragResource, HostEvent, RequestId, UpdateTaskAction},
    supervisor::QuitInspection,
};
use dsh_prelude::{
    anyhow::{Result, bail, ensure},
    async_trait,
    tokio::sync::watch,
};

/// Services shared by the native Host and its desktop control channel.
#[async_trait]
pub trait DesktopServices: Send + Sync {
    async fn active_tasks(&self) -> Result<bool>;
    async fn scheduled_tasks(&self) -> Result<bool>;
    async fn drag_resource(&self, address: &str) -> Result<Option<DragResource>>;
}

#[derive(Clone, Copy, Default)]
struct State {
    requests: usize,
    generation: u64,
    locked: bool,
    stopped: bool,
}

/// Hold an admission guard across each Host API request, including error paths.
pub struct RequestAdmission(watch::Sender<State>);

impl Default for RequestAdmission {
    fn default() -> Self {
        Self(watch::Sender::new(State::default()))
    }
}

#[must_use]
pub struct AdmittedRequest<'a>(&'a RequestAdmission);

impl Drop for AdmittedRequest<'_> {
    fn drop(&mut self) {
        self.0.0.send_modify(|state| state.requests -= 1);
    }
}

impl RequestAdmission {
    /// A closed admission window maps to an empty HTTP 503.
    pub fn admit(&self) -> Option<AdmittedRequest<'_>> {
        self.0
            .send_if_modified(|state| {
                if state.locked || state.stopped {
                    return false;
                }
                state.requests += 1;
                true
            })
            .then(|| AdmittedRequest(self))
    }

    pub fn stop(&self) {
        self.0.send_modify(|state| state.stopped = true);
    }

    fn ensure_running(&self) -> Result<()> {
        ensure!(!self.0.borrow().stopped, "desktop update: Host is stopping");
        Ok(())
    }

    pub async fn update_tasks(
        &self,
        action: UpdateTaskAction,
        services: &dyn DesktopServices,
    ) -> Result<bool> {
        self.ensure_running()?;
        let mut changes = self.0.subscribe();
        let mut generation = None;
        if matches!(action, UpdateTaskAction::Lock | UpdateTaskAction::Unlock) {
            self.0.send_if_modified(|state| {
                if state.stopped {
                    return false;
                }
                state.generation += 1;
                state.locked = action == UpdateTaskAction::Lock;
                generation = Some(state.generation);
                true
            });
            self.ensure_running()?;
        }
        let locked_generation = generation.filter(|_| action == UpdateTaskAction::Lock);
        if let Some(generation) = locked_generation {
            changes
                .wait_for(|state| {
                    state.requests == 0 || state.stopped || state.generation != generation
                })
                .await?;
            self.check_generation(generation)?;
        }
        let active = services.active_tasks().await;
        self.ensure_running()?;
        if let Some(generation) = locked_generation {
            self.check_generation(generation)?;
        }
        active
    }

    fn check_generation(&self, generation: u64) -> Result<()> {
        let state = self.0.borrow();
        if state.stopped {
            bail!("desktop update: Host is stopping");
        }
        ensure!(
            state.generation == generation,
            "desktop update: admission lock was superseded"
        );
        Ok(())
    }

    pub async fn inspect_quit(&self, services: &dyn DesktopServices) -> Result<QuitInspection> {
        ensure!(!self.0.borrow().stopped, "desktop quit: Host is stopping");
        Ok(QuitInspection {
            active_tasks: services.active_tasks().await?,
            scheduled_tasks: services.scheduled_tasks().await?,
        })
    }

    pub async fn update_reply(
        &self,
        request_id: RequestId,
        action: UpdateTaskAction,
        services: &dyn DesktopServices,
    ) -> HostEvent {
        let (active, error) = match self.update_tasks(action, services).await {
            Ok(active) => (active, None),
            Err(error) => (true, Some(error.to_string())),
        };
        HostEvent::UpdateTasks {
            request_id,
            active,
            error,
        }
    }

    pub async fn quit_reply(
        &self,
        request_id: RequestId,
        services: &dyn DesktopServices,
    ) -> HostEvent {
        let (active_tasks, scheduled_tasks, error) = match self.inspect_quit(services).await {
            Ok(inspection) => (inspection.active_tasks, inspection.scheduled_tasks, None),
            Err(error) => (true, false, Some(error.to_string())),
        };
        HostEvent::QuitInspection {
            request_id,
            active_tasks,
            scheduled_tasks,
            error,
        }
    }

    /// The control loop owns this future and cancels it on drag cancellation or shutdown.
    pub async fn drag_reply(
        &self,
        request_id: RequestId,
        address: &str,
        services: &dyn DesktopServices,
    ) -> HostEvent {
        let result = async {
            ensure!(!self.0.borrow().stopped, "Host stopping");
            services.drag_resource(address).await
        }
        .await;
        let (resource, error) = match result {
            Ok(resource) => (resource, None),
            Err(error) => {
                dsh_prelude::tracing::warn!(%error, "desktop file drag lookup failed");
                (None, Some("File drag resource unavailable".into()))
            }
        };
        HostEvent::FileDragResource {
            request_id,
            resource,
            error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::{pin_mut, poll};

    struct Idle;

    #[async_trait]
    impl DesktopServices for Idle {
        async fn active_tasks(&self) -> Result<bool> {
            Ok(false)
        }
        async fn scheduled_tasks(&self) -> Result<bool> {
            Ok(false)
        }
        async fn drag_resource(&self, _address: &str) -> Result<Option<DragResource>> {
            Ok(None)
        }
    }

    #[test]
    fn update_lock_waits_for_admitted_request_and_rejects_new_work() {
        dsh_prelude::futures::executor::block_on(async {
            let admission = RequestAdmission::default();
            let request = admission.admit().unwrap();
            let lock = admission.update_tasks(UpdateTaskAction::Lock, &Idle);
            pin_mut!(lock);
            assert!(poll!(&mut lock).is_pending());
            assert!(admission.admit().is_none());
            drop(request);
            assert!(!lock.await.unwrap());
            assert!(admission.admit().is_none());
            assert!(
                !admission
                    .update_tasks(UpdateTaskAction::Unlock, &Idle)
                    .await
                    .unwrap()
            );
            assert!(admission.admit().is_some());
        });
    }
}

pub mod authentication;
pub mod control;
pub mod fatal_diagnostic;

pub use authentication::{
    DesktopAuthenticationEndKind, DesktopAuthenticationOutcome, DesktopSecretReceiver,
    decode_base64url, is_valid_base64url_secret, validate_desktop_auth_message,
    validate_no_duplicate,
};
pub use control::{
    AgentTaskFacts, DesktopHostControlMessage, DesktopQuitInspection, DesktopUpdateTaskControl,
    FileDragRequests, JobTaskFacts, LocalDragResource, OperationDiagnosticBudget,
    PlatformSessionPublisher, UpdateTaskAction as DesktopUpdateTaskAction,
    desktop_package_manager_path, has_desktop_active_tasks, has_scheduled_tasks,
    parse_control_message, runtime_archive_path, sha256_hex, unavailable_quit_inspection,
    verified_drag_resource, windows_console_event_result,
};
pub use fatal_diagnostic::{
    MAX_FATAL_DIAGNOSTIC_CHARS, MAX_ORIGINAL_ERROR_CHARS, MAX_STARTUP_ENTRY_CHARS,
    StartupDiagnosticMetadata, format_fatal_diagnostic, render_startup_sections,
};
