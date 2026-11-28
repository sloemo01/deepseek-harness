//! Permission-page projection and action serialization (`client/controller.ts`).
//!
//! The reactive store, epoch invalidation, busy flags, toast sequencing and read
//! settlement semantics are exact. Network operations are injected through the
//! narrow `CuaAccessRemote` facade (the typert-generated `remote.cuaAccess`
//! cross-lane service), keeping this unit platform-neutral.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// The enabled Host provider probe result and the runtime permission observations.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PermissionData {
    pub windows_provider: Option<bool>,
    pub runtime: Option<RuntimeConfiguration>,
    pub system: Option<SystemPermissionState>,
    pub applications: Option<CuaApplicationStateWire>,
    pub icons: Option<BTreeMap<String, String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeConfiguration {
    pub persistent: bool,
    pub writable: bool,
}

/// Wire-level application state used by the permission page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaApplicationStateWire {
    pub allowed_apps: Vec<ApplicationGrantWire>,
    pub blocked_apps: Vec<ApplicationGrantWire>,
    pub persistent_available: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationGrantWire {
    pub id: String,
    pub name: String,
    pub executable_path: Option<String>,
}

/// Tagged native permission observation (`access-types.ts` CuaSystemPermissionState).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "platform", rename_all = "lowercase")]
pub enum SystemPermissionState {
    Darwin {
        accessibility: bool,
        screen_recording: bool,
        launch_application: Option<LaunchApplication>,
    },
    Windows {
        session_locked: Option<bool>,
        capture_available: bool,
        elevated: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchApplication {
    pub name: String,
    pub path: String,
    pub icon: Option<String>,
}

/// Query failures retain the last observation without presenting it as current.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query<T> {
    pub value: Option<T>,
    pub busy: bool,
    pub error: Option<String>,
}

impl<T> Default for Query<T> {
    fn default() -> Self {
        Self {
            value: None,
            busy: false,
            error: None,
        }
    }
}

/// Operation outcome toast; `id` sequences replacement exactly like the source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PermissionToast {
    Requested { id: u64 },
    Opened { id: u64 },
    Revoked { id: u64 },
    RetryAllowed { id: u64 },
    Failed { id: u64, message: String },
}

/// Independently settled observations; the overall busy flag follows the latest refresh.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PermissionView {
    pub windows_provider: Query<bool>,
    pub runtime: Query<RuntimeConfiguration>,
    pub system: Query<SystemPermissionState>,
    pub applications: Query<CuaApplicationStateWire>,
    pub icons: Query<BTreeMap<String, String>>,
    pub busy: bool,
    pub changing: bool,
    pub toast: Option<PermissionToast>,
}

/// Toast kinds emitted by successful management operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Requested,
    Opened,
    Revoked,
    RetryAllowed,
}

impl ActionKind {
    fn toast(self, id: u64) -> PermissionToast {
        match self {
            Self::Requested => PermissionToast::Requested { id },
            Self::Opened => PermissionToast::Opened { id },
            Self::Revoked => PermissionToast::Revoked { id },
            Self::RetryAllowed => PermissionToast::RetryAllowed { id },
        }
    }
}

/// The reducer core of `PermissionController`: every state transition is a pure,
/// ordered reduction so Host and test drivers observe identical sequences.
#[derive(Default)]
pub struct PermissionProjection {
    pub view: PermissionView,
    epoch: u64,
    sequence: u64,
    closed: bool,
}

impl PermissionProjection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn close(&mut self) {
        self.closed = true;
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Update query admission from the management operation's synchronous notification.
    pub fn set_changing(&mut self, changing: bool) {
        if self.closed || changing == self.view.changing {
            return;
        }
        self.epoch += 1;
        self.view.changing = changing;
        self.view.busy = true;
        self.view.windows_provider.busy = false;
        self.view.runtime.busy = true;
        self.view.system.busy = true;
        self.view.applications.busy = true;
        self.view.icons.busy = true;
    }

    /// Admission of one refresh/action. Returns the epoch/sequence pair the async
    /// driver must present back with each settlement, or None when superseded/closed.
    pub fn begin_operation(&mut self) -> Option<(u64, u64)> {
        if self.closed || self.view.changing {
            return None;
        }
        let epoch = self.epoch;
        self.sequence += 1;
        let sequence = self.sequence;
        self.view.busy = true;
        self.view.windows_provider.busy = false;
        self.view.runtime.busy = true;
        self.view.system.busy = true;
        self.view.applications.busy = true;
        self.view.icons.busy = true;
        Some((epoch, sequence))
    }

    fn current(&self, epoch: u64) -> bool {
        !self.closed && epoch == self.epoch
    }

    /// Action settlement: success emits the kind toast, failure the error message.
    pub fn settle_action(
        &mut self,
        epoch: u64,
        sequence: u64,
        kind: Option<ActionKind>,
        outcome: Result<(), String>,
    ) {
        if !self.current(epoch) {
            return;
        }
        match (kind, outcome) {
            (Some(kind), Ok(())) => self.view.toast = Some(kind.toast(sequence)),
            (_, Err(message)) => {
                self.view.toast = Some(PermissionToast::Failed {
                    id: sequence,
                    message,
                })
            }
            (None, Ok(())) => {}
        }
    }

    /// One read settlement; failed reads retain the last value without presenting
    /// it as current.
    pub fn settle_read(
        &mut self,
        epoch: u64,
        key: PermissionKey,
        outcome: Result<PermissionValue, String>,
    ) {
        if !self.current(epoch) {
            return;
        }
        match outcome {
            Ok(value) => {
                match (key, value) {
                    (PermissionKey::WindowsProvider, PermissionValue::WindowsProvider(v)) => {
                        self.view.windows_provider.value = Some(v);
                    }
                    (PermissionKey::Runtime, PermissionValue::Runtime(v)) => {
                        self.view.runtime.value = Some(v);
                    }
                    (PermissionKey::System, PermissionValue::System(v)) => {
                        self.view.system.value = Some(v);
                    }
                    (PermissionKey::Applications, PermissionValue::Applications(v)) => {
                        self.view.applications.value = Some(v);
                    }
                    (PermissionKey::Icons, PermissionValue::Icons(v)) => {
                        self.view.icons.value = Some(v);
                    }
                    _ => return,
                }
                *self.query_parts(key).0 = None;
            }
            Err(message) => {
                *self.query_parts(key).0 = Some(message);
            }
        }
        *self.query_parts(key).1 = false;
    }

    /// The Windows helper can be missing before its first permission response:
    /// after the system read settles empty, the provider probe becomes busy.
    pub fn begin_windows_provider_probe(&mut self, epoch: u64) -> bool {
        if !self.current(epoch) || self.view.system.value.is_some() {
            return false;
        }
        self.view.windows_provider.busy = true;
        true
    }

    /// Refresh settlement: the overall busy flag clears only for the latest sequence.
    pub fn settle_refresh(&mut self, epoch: u64, sequence: u64) {
        if self.current(epoch) && self.sequence == sequence {
            self.view.busy = false;
        }
    }

    /// Toast dismissal after UI withdrawal is a no-op.
    pub fn dismiss_toast(&mut self) {
        if !self.closed {
            self.view.toast = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionKey {
    WindowsProvider,
    Runtime,
    System,
    Applications,
    Icons,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum PermissionValue {
    WindowsProvider(bool),
    Runtime(RuntimeConfiguration),
    System(SystemPermissionState),
    Applications(CuaApplicationStateWire),
    Icons(BTreeMap<String, String>),
}

impl PermissionProjection {
    fn query_parts(&mut self, key: PermissionKey) -> (&mut Option<String>, &mut bool) {
        match key {
            PermissionKey::WindowsProvider => (
                &mut self.view.windows_provider.error,
                &mut self.view.windows_provider.busy,
            ),
            PermissionKey::Runtime => (&mut self.view.runtime.error, &mut self.view.runtime.busy),
            PermissionKey::System => (&mut self.view.system.error, &mut self.view.system.busy),
            PermissionKey::Applications => (
                &mut self.view.applications.error,
                &mut self.view.applications.busy,
            ),
            PermissionKey::Icons => (&mut self.view.icons.error, &mut self.view.icons.busy),
        }
    }
}

/// systemReady: native permission responses validate the closed platform union.
pub fn system_ready(system: &SystemPermissionState) -> bool {
    match system {
        SystemPermissionState::Darwin {
            accessibility,
            screen_recording,
            ..
        } => *accessibility && *screen_recording,
        SystemPermissionState::Windows {
            session_locked,
            capture_available,
            ..
        } => *session_locked == Some(false) && *capture_available,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_ready_matches_platform_rules() {
        assert!(system_ready(&SystemPermissionState::Darwin {
            accessibility: true,
            screen_recording: true,
            launch_application: None,
        }));
        assert!(!system_ready(&SystemPermissionState::Darwin {
            accessibility: true,
            screen_recording: false,
            launch_application: None,
        }));
        assert!(system_ready(&SystemPermissionState::Windows {
            session_locked: Some(false),
            capture_available: true,
            elevated: false,
        }));
        // Null session lock means no usable console session was verified.
        assert!(!system_ready(&SystemPermissionState::Windows {
            session_locked: None,
            capture_available: true,
            elevated: false,
        }));
        assert!(!system_ready(&SystemPermissionState::Windows {
            session_locked: Some(true),
            capture_available: true,
            elevated: false,
        }));
    }

    #[test]
    fn operations_mark_queries_busy_and_settle_in_order() {
        let mut projection = PermissionProjection::new();
        let (epoch, sequence) = projection.begin_operation().unwrap();
        assert!(projection.view.busy);
        assert!(projection.view.system.busy);
        assert!(!projection.view.windows_provider.busy);
        projection.settle_action(epoch, sequence, Some(ActionKind::Revoked), Ok(()));
        assert_eq!(
            projection.view.toast,
            Some(PermissionToast::Revoked { id: sequence })
        );
        projection.settle_refresh(epoch, sequence);
        assert!(!projection.view.busy);
    }

    #[test]
    fn superseded_operations_drop_results() {
        let mut projection = PermissionProjection::new();
        let (first_epoch, first_sequence) = projection.begin_operation().unwrap();
        // A bundle change invalidates the epoch before the operation settles.
        projection.set_changing(true);
        projection.settle_action(
            first_epoch,
            first_sequence,
            Some(ActionKind::Opened),
            Ok(()),
        );
        assert_eq!(projection.view.toast, None);
        projection.settle_read(
            first_epoch,
            PermissionKey::System,
            Ok(PermissionValue::System(SystemPermissionState::Windows {
                session_locked: Some(false),
                capture_available: true,
                elevated: false,
            })),
        );
        assert!(projection.view.system.value.is_none());
    }

    #[test]
    fn failed_actions_emit_failure_toast_with_message() {
        let mut projection = PermissionProjection::new();
        let (epoch, sequence) = projection.begin_operation().unwrap();
        projection.settle_action(epoch, sequence, None, Err("denied".into()));
        assert_eq!(
            projection.view.toast,
            Some(PermissionToast::Failed {
                id: sequence,
                message: "denied".into()
            })
        );
    }

    #[test]
    fn failed_reads_keep_values_and_report_errors() {
        let mut projection = PermissionProjection::new();
        let (epoch, _) = projection.begin_operation().unwrap();
        projection.settle_read(
            epoch,
            PermissionKey::Icons,
            Ok(PermissionValue::Icons(BTreeMap::from([(
                "/a".to_owned(),
                "data:image/png;base64,x".to_owned(),
            )]))),
        );
        projection.settle_read(epoch, PermissionKey::Icons, Err("io".into()));
        assert!(projection.view.icons.value.is_some());
        assert_eq!(projection.view.icons.error.as_deref(), Some("io"));
        assert!(!projection.view.icons.busy);
    }

    #[test]
    fn changing_blocks_admission() {
        let mut projection = PermissionProjection::new();
        projection.set_changing(true);
        assert!(projection.begin_operation().is_none());
    }
}
