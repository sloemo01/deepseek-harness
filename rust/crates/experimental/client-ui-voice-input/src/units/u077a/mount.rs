//! Transactional mounting semantics for the optional voice-input contribution.
//!
//! The browser oracle mounts the generated speech Remote first, then registers
//! locale dictionaries and three UI slots behind injected services. This native
//! transaction preserves the externally visible ordering and rollback contract
//! without embedding a Cordis runtime: shell adapters provide narrow Remote and
//! UI registration capabilities and this type owns their settlement order.

use dsh_prelude::async_trait;

use crate::units::u077a::lifecycle::VOICE_SLOT_REGISTRATIONS;

/// Narrow generated-Remote contribution seam supplied by the native shell.
#[async_trait]
pub trait VoiceRemoteContribution: Send {
    /// Mount the optional speech Remote. Returning `Err` aborts before UI registration.
    async fn mount_remote(&mut self) -> Result<(), String>;
    /// Withdraw the Remote contribution.
    async fn dispose_remote(&mut self) -> Result<(), String>;
}

/// Narrow UI registration seam for the three voice slots and locale namespace.
#[async_trait]
pub trait VoiceUiRegistration: Send {
    /// Register voice UI contributions after the Remote exists.
    async fn mount_ui(&mut self) -> Result<(), String>;
    /// Withdraw UI contributions. The browser disposal order intentionally runs
    /// UI withdrawal before Remote withdrawal.
    async fn dispose_ui(&mut self) -> Result<(), String>;
}

/// Lifecycle state of one mount transaction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VoiceMountState {
    #[default]
    Unmounted,
    /// Remote exists but UI registration failed or has not completed.
    RemoteMounted,
    /// Remote and UI are both registered.
    Mounted,
    /// Normal withdrawal completed.
    Disposed,
    /// Cleanup failed; retrying `dispose` is the only safe continuation.
    Faulted,
}

/// Error stage and original/cleanup message. Rollback preserves the original UI
/// registration failure only when both cleanup operations succeed; otherwise
/// the cleanup failure is surfaced exactly like the oracle promise chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceMountError {
    pub stage: &'static str,
    pub message: String,
}

impl VoiceMountError {
    fn new(stage: &'static str, message: impl Into<String>) -> Self {
        Self {
            stage,
            message: message.into(),
        }
    }
}
impl std::fmt::Display for VoiceMountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.stage, self.message)
    }
}
impl std::error::Error for VoiceMountError {}

/// Owning transaction equivalent to `mountVoiceInput`.
pub struct VoiceMountTransaction<R, U> {
    remote: R,
    ui: U,
    state: VoiceMountState,
}

impl<R, U> VoiceMountTransaction<R, U> {
    pub const fn new(remote: R, ui: U) -> Self {
        Self {
            remote,
            ui,
            state: VoiceMountState::Unmounted,
        }
    }
    pub const fn state(&self) -> VoiceMountState {
        self.state
    }
    pub const fn remote(&self) -> &R {
        &self.remote
    }
    pub const fn ui(&self) -> &U {
        &self.ui
    }
    /// Static slot contract registered by `registerUi`.
    pub fn slot_registrations() -> &'static [crate::units::u077a::lifecycle::VoiceSlotRegistration]
    {
        &VOICE_SLOT_REGISTRATIONS
    }
}

impl<R: VoiceRemoteContribution, U: VoiceUiRegistration> VoiceMountTransaction<R, U> {
    /// Mount Remote first, then UI. UI failure is rolled back through UI and
    /// Remote disposal in that order before the original failure is returned.
    pub async fn mount(&mut self) -> Result<(), VoiceMountError> {
        if !matches!(
            self.state,
            VoiceMountState::Unmounted | VoiceMountState::Disposed
        ) {
            return Err(VoiceMountError::new(
                "mount-state",
                "voice input is already mounted",
            ));
        }
        self.remote
            .mount_remote()
            .await
            .map_err(|error| VoiceMountError::new("remote-mount", error))?;
        self.state = VoiceMountState::RemoteMounted;
        if let Err(original) = self.ui.mount_ui().await {
            if let Err(error) = self.ui.dispose_ui().await {
                self.state = VoiceMountState::Faulted;
                return Err(VoiceMountError::new("ui-rollback", error));
            }
            if let Err(error) = self.remote.dispose_remote().await {
                self.state = VoiceMountState::Faulted;
                return Err(VoiceMountError::new("remote-rollback", error));
            }
            self.state = VoiceMountState::Unmounted;
            return Err(VoiceMountError::new("ui-mount", original));
        }
        self.state = VoiceMountState::Mounted;
        Ok(())
    }

    /// Join withdrawal in the oracle order: UI first, Remote second. If UI
    /// disposal fails, Remote disposal is not attempted because the browser
    /// async disposer's first rejection short-circuits the chain.
    pub async fn dispose(&mut self) -> Result<(), VoiceMountError> {
        match self.state {
            VoiceMountState::Unmounted | VoiceMountState::Disposed => {
                self.state = VoiceMountState::Disposed;
                return Ok(());
            }
            VoiceMountState::RemoteMounted => {}
            VoiceMountState::Mounted | VoiceMountState::Faulted => {
                self.ui
                    .dispose_ui()
                    .await
                    .map_err(|error| VoiceMountError::new("ui-dispose", error))?;
            }
        }
        self.remote
            .dispose_remote()
            .await
            .map_err(|error| VoiceMountError::new("remote-dispose", error))?;
        self.state = VoiceMountState::Disposed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Part {
        events: Arc<Mutex<Vec<&'static str>>>,
        fail_mount: bool,
    }
    #[async_trait]
    impl VoiceRemoteContribution for Part {
        async fn mount_remote(&mut self) -> Result<(), String> {
            self.events.lock().unwrap().push("remote-mount");
            Ok(())
        }
        async fn dispose_remote(&mut self) -> Result<(), String> {
            self.events.lock().unwrap().push("remote-dispose");
            Ok(())
        }
    }
    #[async_trait]
    impl VoiceUiRegistration for Part {
        async fn mount_ui(&mut self) -> Result<(), String> {
            self.events.lock().unwrap().push("ui-mount");
            if self.fail_mount {
                Err("slot service missing".into())
            } else {
                Ok(())
            }
        }
        async fn dispose_ui(&mut self) -> Result<(), String> {
            self.events.lock().unwrap().push("ui-dispose");
            Ok(())
        }
    }

    fn runtime() -> dsh_prelude::tokio::runtime::Runtime {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn mount_and_withdrawal_order_match_oracle() {
        runtime().block_on(async {
            let events = Arc::new(Mutex::new(Vec::new()));
            let remote = Part {
                events: events.clone(),
                fail_mount: false,
            };
            let ui = Part {
                events: events.clone(),
                fail_mount: false,
            };
            let mut mount = VoiceMountTransaction::new(remote, ui);
            mount.mount().await.unwrap();
            assert_eq!(mount.state(), VoiceMountState::Mounted);
            mount.dispose().await.unwrap();
            assert_eq!(
                events.lock().unwrap().as_slice(),
                ["remote-mount", "ui-mount", "ui-dispose", "remote-dispose"]
            );
        });
    }

    #[test]
    fn ui_failure_rolls_back_remote_after_ui_disposal() {
        runtime().block_on(async {
            let events = Arc::new(Mutex::new(Vec::new()));
            let remote = Part {
                events: events.clone(),
                fail_mount: false,
            };
            let ui = Part {
                events: events.clone(),
                fail_mount: true,
            };
            let mut mount = VoiceMountTransaction::new(remote, ui);
            let error = mount.mount().await.unwrap_err();
            assert_eq!(error.stage, "ui-mount");
            assert_eq!(error.message, "slot service missing");
            assert_eq!(mount.state(), VoiceMountState::Unmounted);
            assert_eq!(
                events.lock().unwrap().as_slice(),
                ["remote-mount", "ui-mount", "ui-dispose", "remote-dispose"]
            );
        });
    }

    #[test]
    fn slot_contract_contains_composer_config_and_activation() {
        let names: Vec<_> = VoiceMountTransaction::<Part, Part>::slot_registrations()
            .iter()
            .map(|slot| slot.name)
            .collect();
        assert_eq!(
            names,
            [
                "conversation.input.activity",
                "plugins.bundle.config",
                "plugins.bundle.activation"
            ]
        );
    }
}
