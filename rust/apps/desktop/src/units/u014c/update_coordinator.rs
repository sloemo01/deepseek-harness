//! User-authorized downloads and separate installation of one version-bound Desktop release.

use std::sync::{Arc, Mutex};

use dsh_prelude::anyhow::{bail, ensure};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::Mutex as AsyncMutex;

use crate::units::u014b::mandatory_update_window::{
    DesktopUpdateDownloadFailure, DesktopUpdateOperation, DesktopUpdatePhase,
    DesktopUpdatePreparationFailureKind, DesktopUpdateState,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

impl DesktopUpdateChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

/// Read the packaged channel; older manifests retain their existing nightly behavior.
pub fn desktop_update_channel(
    manifest: &serde_json::Value,
) -> dsh_prelude::anyhow::Result<DesktopUpdateChannel> {
    ensure!(
        manifest.is_object(),
        "desktop update: invalid application manifest"
    );
    let Some(channel) = manifest.get("dshDesktopUpdateChannel") else {
        return Ok(DesktopUpdateChannel::Nightly);
    };
    match channel.as_str() {
        Some("nightly") => Ok(DesktopUpdateChannel::Nightly),
        Some("stable") => Ok(DesktopUpdateChannel::Stable),
        _ => bail!("desktop update: invalid packaged channel"),
    }
}

/// Only explicitly safe main-process facts may be exposed as technical details.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopUpdatePreparationError {
    pub kind: DesktopUpdatePreparationFailureKind,
    pub message: String,
    pub technical_details: Option<String>,
}

impl DesktopUpdatePreparationError {
    pub fn new(
        kind: DesktopUpdatePreparationFailureKind,
        message: impl Into<String>,
        technical_details: Option<String>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            technical_details,
        }
    }
}

impl std::fmt::Display for DesktopUpdatePreparationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DesktopUpdatePreparationError {}

/// Error carrying safe filesystem fields for download diagnostics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodedUpdateError {
    pub code: String,
    pub message: String,
    pub path: Option<String>,
    pub dest: Option<String>,
}

impl std::fmt::Display for CodedUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CodedUpdateError {}

/// Preserve current download diagnostics; never infer a cause from an older cleanup failure.
pub fn download_failure_details(
    error: &dsh_prelude::anyhow::Error,
) -> (Option<DesktopUpdateDownloadFailure>, Option<String>) {
    let Some(error) = error.downcast_ref::<CodedUpdateError>() else {
        return (None, None);
    };
    let kind = match error.code.as_str() {
        "ENOSPC" => Some(DesktopUpdateDownloadFailure::Space),
        "EACCES" | "EPERM" | "EROFS" => Some(DesktopUpdateDownloadFailure::Permission),
        "EBUSY" => Some(DesktopUpdateDownloadFailure::Busy),
        _ => None,
    };
    let details = [
        Some(error.code.as_str()),
        Some(error.message.as_str()),
        error.path.as_deref(),
        error.dest.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n");
    (kind, Some(details))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressInfo {
    pub percent: f64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdateInfo {
    pub version: String,
}

pub trait UpdateCancellation: Send + Sync {
    fn cancel(&self);
}

pub struct UpdateCheckOutcome {
    pub update_info: UpdateInfo,
    pub is_update_available: bool,
    pub cancellation_token: Option<Arc<dyn UpdateCancellation>>,
}

/// Process-owned updater boundary, replaceable at network/platform tests.
#[async_trait]
pub trait DesktopUpdater: Send + Sync {
    fn set_auto_download(&self, enabled: bool);
    fn set_auto_install_on_app_quit(&self, enabled: bool);
    fn select_channel(&self, channel: DesktopUpdateChannel);
    async fn check_for_updates(&self) -> dsh_prelude::anyhow::Result<Option<UpdateCheckOutcome>>;
    async fn download_update(&self) -> dsh_prelude::anyhow::Result<()>;
    fn quit_and_install(
        &self,
        is_silent: bool,
        is_force_run_after: bool,
    ) -> dsh_prelude::anyhow::Result<()>;
}

#[async_trait]
pub trait DesktopUpdateDiscard: Send + Sync {
    async fn discard(&self, updater: &Arc<dyn DesktopUpdater>) -> dsh_prelude::anyhow::Result<()>;
}

struct NoopDiscard;

#[async_trait]
impl DesktopUpdateDiscard for NoopDiscard {
    async fn discard(&self, _updater: &Arc<dyn DesktopUpdater>) -> dsh_prelude::anyhow::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReleaseKind {
    None,
    Checked,
    Downloaded,
    HandedOff,
}

#[derive(Clone, Debug)]
struct Release {
    kind: ReleaseKind,
    version: Option<String>,
}

impl Default for Release {
    fn default() -> Self {
        Self {
            kind: ReleaseKind::None,
            version: None,
        }
    }
}

struct CoordinatorState {
    current: DesktopUpdateState,
    release: Release,
    disposed: bool,
    generation: u64,
    switching: u64,
    download_generation: u64,
    cancellation: Option<Arc<dyn UpdateCancellation>>,
    configuration_error: Option<DesktopUpdateOperation>,
    channel: DesktopUpdateChannel,
    install_running: bool,
    download_running: bool,
}

impl Default for CoordinatorState {
    fn default() -> Self {
        Self {
            current: DesktopUpdateState {
                phase: DesktopUpdatePhase::Idle,
                ..DesktopUpdateState::default()
            },
            release: Release::default(),
            disposed: false,
            generation: 0,
            switching: 0,
            download_generation: 0,
            cancellation: None,
            configuration_error: None,
            channel: DesktopUpdateChannel::Nightly,
            install_running: false,
            download_running: false,
        }
    }
}

type Publish = dyn Fn(DesktopUpdateState) + Send + Sync;
type Flag = dyn Fn() -> bool + Send + Sync;
type Version = dyn Fn() -> String + Send + Sync;
type BeforeRestart = dyn Fn() -> std::pin::Pin<
        Box<dyn std::future::Future<Output = dsh_prelude::anyhow::Result<bool>> + Send>,
    > + Send
    + Sync;
type DownloadResult = dyn Fn(bool, Option<&'static str>) + Send + Sync;

/// Owns one updater target until its download and installation settle.
pub struct DesktopUpdateCoordinator {
    publish: Arc<Publish>,
    before_restart: Arc<BeforeRestart>,
    updater: Arc<dyn DesktopUpdater>,
    enabled: Arc<Flag>,
    current_version: Arc<Version>,
    download_result: Option<Arc<DownloadResult>>,
    discard: Arc<dyn DesktopUpdateDiscard>,
    state: Mutex<CoordinatorState>,
    check_lock: AsyncMutex<()>,
    download_lock: AsyncMutex<()>,
    install_lock: AsyncMutex<()>,
    switch_lock: AsyncMutex<()>,
}

impl DesktopUpdateCoordinator {
    pub fn new(
        publish: impl Fn(DesktopUpdateState) + Send + Sync + 'static,
        before_restart: impl Fn() -> std::pin::Pin<
            Box<dyn std::future::Future<Output = dsh_prelude::anyhow::Result<bool>> + Send>,
        > + Send
        + Sync
        + 'static,
        updater: Arc<dyn DesktopUpdater>,
        enabled: impl Fn() -> bool + Send + Sync + 'static,
        current_version: impl Fn() -> String + Send + Sync + 'static,
        download_result: Option<Arc<DownloadResult>>,
        channel: DesktopUpdateChannel,
        discard: Option<Arc<dyn DesktopUpdateDiscard>>,
    ) -> Self {
        updater.set_auto_download(false);
        updater.set_auto_install_on_app_quit(false);
        updater.select_channel(channel);
        let mut initial = CoordinatorState::default();
        initial.channel = channel;
        Self {
            publish: Arc::new(publish),
            before_restart: Arc::new(before_restart),
            updater,
            enabled: Arc::new(enabled),
            current_version: Arc::new(current_version),
            download_result,
            discard: discard.unwrap_or_else(|| Arc::new(NoopDiscard)),
            state: Mutex::new(initial),
            check_lock: AsyncMutex::new(()),
            download_lock: AsyncMutex::new(()),
            install_lock: AsyncMutex::new(()),
            switch_lock: AsyncMutex::new(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CoordinatorState> {
        self.state
            .lock()
            .expect("desktop update coordinator poisoned")
    }

    fn candidate(state: &CoordinatorState) -> Option<String> {
        if state.release.kind == ReleaseKind::None {
            None
        } else {
            state.release.version.clone()
        }
    }

    fn downloaded(state: &CoordinatorState) -> bool {
        matches!(
            state.release.kind,
            ReleaseKind::Downloaded | ReleaseKind::HandedOff
        )
    }

    fn assert_live(state: &CoordinatorState) -> dsh_prelude::anyhow::Result<()> {
        ensure!(!state.disposed, "desktop update: coordinator is disposed");
        Ok(())
    }

    fn set_state(&self, next: DesktopUpdateState) -> DesktopUpdateState {
        let publish_state = {
            let mut state = self.lock();
            if state.disposed {
                None
            } else {
                state.current = next.clone();
                Some(next.clone())
            }
        };
        if let Some(state) = publish_state {
            (self.publish)(state);
        }
        next
    }

    fn failure(
        &self,
        error: &dsh_prelude::anyhow::Error,
        failed_operation: DesktopUpdateOperation,
    ) -> DesktopUpdateState {
        let candidate = Self::candidate(&self.lock());
        let preparation = error.downcast_ref::<DesktopUpdatePreparationError>();
        let (download_failure, download_details) =
            if failed_operation == DesktopUpdateOperation::Download {
                download_failure_details(error)
            } else {
                (None, None)
            };
        DesktopUpdateState {
            phase: DesktopUpdatePhase::Error,
            version: candidate,
            message: Some(format!("{error:#}")),
            technical_details: preparation
                .and_then(|error| error.technical_details.clone())
                .or(download_details),
            percent: None,
            failed_operation: Some(failed_operation),
            preparation_failure: preparation.map(|error| error.kind),
            download_failure,
        }
    }

    /// Latest observable state; complete download identity remains main-process-owned.
    pub fn state(&self) -> DesktopUpdateState {
        self.lock().current.clone()
    }

    pub fn configuration_failure(&self) -> Option<DesktopUpdateOperation> {
        self.lock().configuration_error
    }

    pub fn selected_channel(&self) -> DesktopUpdateChannel {
        self.lock().channel
    }

    pub fn revision(&self) -> u64 {
        self.lock().generation
    }

    /// Suspend ordinary updates when settings or previous-target cleanup are invalid.
    pub fn suspend_configuration(&self, detail: &str, startup: bool) {
        self.lock().configuration_error = Some(DesktopUpdateOperation::Configuration);
        self.set_state(DesktopUpdateState {
            phase: DesktopUpdatePhase::Error,
            failed_operation: Some(DesktopUpdateOperation::Configuration),
            message: Some(detail.to_owned()),
            ..DesktopUpdateState::default()
        });
        let _ = startup;
    }

    /// Persist a UI choice, retire the old target, and check the selected feed.
    pub async fn switch_channel(
        &self,
        channel: DesktopUpdateChannel,
        persist: impl std::future::Future<Output = dsh_prelude::anyhow::Result<()>>,
    ) -> dsh_prelude::anyhow::Result<SwitchChannelResult> {
        {
            let state = self.lock();
            Self::assert_live(&state)?;
            ensure!(
                !state.install_running
                    && state.current.phase != DesktopUpdatePhase::Installing
                    && state.release.kind != ReleaseKind::HandedOff,
                "desktop update: installation is in progress"
            );
        }
        let _serial = self.switch_lock.lock().await;
        self.lock().switching += 1;
        let result = async {
            {
                let state = self.lock();
                Self::assert_live(&state)?;
                if channel == state.channel && state.configuration_error.is_none() {
                    return Ok(SwitchChannelResult::Unchanged);
                }
            }
            persist.await?;
            {
                let mut state = self.lock();
                state.generation += 1;
                if let Some(cancellation) = state.cancellation.take() {
                    cancellation.cancel();
                }
                state.release = Release::default();
                Self::assert_live(&state)?;
            }
            // In-flight check/download futures observe the generation change and
            // cannot publish or authorize the retired target.
            if let Err(error) = self.discard.discard(&self.updater).await {
                self.suspend_configuration(
                    "desktop update: could not retire the previous update",
                    false,
                );
                return Err(error);
            }
            {
                let mut state = self.lock();
                state.channel = channel;
                state.configuration_error = None;
            }
            self.updater.select_channel(channel);
            self.set_state(DesktopUpdateState {
                phase: DesktopUpdatePhase::Checking,
                ..DesktopUpdateState::default()
            });
            let result = self.do_check().await;
            if result.phase == DesktopUpdatePhase::Error {
                self.set_state(result.clone());
            }
            Ok(SwitchChannelResult::Applied)
        }
        .await;
        self.lock().switching -= 1;
        result
    }

    /// Check metadata without downloading, joining any current check through the
    /// serialized check operation.
    pub async fn check(&self, manual: bool) -> DesktopUpdateState {
        {
            let state = self.lock();
            if state.disposed
                || state.configuration_error.is_some()
                || state.switching > 0
                || state.install_running
                || Self::downloaded(&state)
            {
                return state.current.clone();
            }
            if !manual
                && state.current.phase == DesktopUpdatePhase::Error
                && state.current.failed_operation == Some(DesktopUpdateOperation::Download)
            {
                return state.current.clone();
            }
        }
        let _serial = self.check_lock.lock().await;
        let result = self.do_check().await;
        if manual && result.phase == DesktopUpdatePhase::Error {
            self.set_state(result.clone());
        }
        result
    }

    /// Download the exact checked version shown in the user's confirmation.
    pub async fn download(&self, version: &str, revision: Option<u64>) -> DesktopUpdateState {
        let generation = {
            let mut state = self.lock();
            if state.disposed
                || revision.unwrap_or(state.generation) != state.generation
                || state.configuration_error.is_some()
                || state.switching > 0
                || Self::downloaded(&state)
                || state.install_running
            {
                return state.current.clone();
            }
            state.download_generation = state.generation;
            state.download_running = true;
            state.generation
        };
        let _serial = self.download_lock.lock().await;
        let result = async {
            // A caller waiting behind an in-progress check still targets the same
            // generation; stale generations return without error or publication.
            if generation != self.lock().generation {
                return self.state();
            }
            {
                let state = self.lock();
                if let Err(error) = Self::assert_live(&state) {
                    return self.failure(&error, DesktopUpdateOperation::Download);
                }
                let candidate = Self::candidate(&state);
                if candidate.is_none() {
                    return self.failure(
                        &dsh_prelude::anyhow::anyhow!(
                            "desktop update: no checked update is available"
                        ),
                        DesktopUpdateOperation::Download,
                    );
                }
                if candidate.as_deref() != Some(version) {
                    return self.failure(
                        &dsh_prelude::anyhow::anyhow!(
                            "desktop update: download confirmation is stale"
                        ),
                        DesktopUpdateOperation::Download,
                    );
                }
            }
            self.set_state(DesktopUpdateState {
                phase: DesktopUpdatePhase::Downloading,
                version: Some(version.to_owned()),
                percent: Some(0.),
                ..DesktopUpdateState::default()
            });
            match self.updater.download_update().await {
                Ok(()) => {
                    if generation != self.lock().generation || self.lock().disposed {
                        return self.state();
                    }
                    if !Self::downloaded(&self.lock()) {
                        return self.set_state(self.failure(
                            &dsh_prelude::anyhow::anyhow!(
                                "desktop update: platform preparation did not report readiness"
                            ),
                            DesktopUpdateOperation::Download,
                        ));
                    }
                    if let Some(report) = &self.download_result {
                        report(true, None);
                    }
                    self.set_state(DesktopUpdateState {
                        phase: DesktopUpdatePhase::Ready,
                        version: Some(version.to_owned()),
                        ..DesktopUpdateState::default()
                    })
                }
                Err(error) => {
                    if generation != self.lock().generation || self.lock().disposed {
                        return self.state();
                    }
                    self.lock().release = Release {
                        kind: ReleaseKind::Checked,
                        version: Some(version.to_owned()),
                    };
                    if let Some(report) = &self.download_result {
                        let reason = if error
                            .downcast_ref::<DesktopUpdatePreparationError>()
                            .is_some()
                        {
                            Some("preparation")
                        } else {
                            Some("download_failed")
                        };
                        report(false, reason);
                    }
                    self.set_state(self.failure(&error, DesktopUpdateOperation::Download))
                }
            }
        }
        .await;
        self.lock().download_running = false;
        result
    }

    /// Install a prepared target after a separate user confirmation.
    pub async fn install(
        &self,
        version: &str,
        revision: Option<u64>,
    ) -> dsh_prelude::anyhow::Result<DesktopUpdateState> {
        {
            let mut state = self.lock();
            Self::assert_live(&state)?;
            if revision.unwrap_or(state.generation) != state.generation {
                return Ok(state.current.clone());
            }
            ensure!(
                state.configuration_error.is_none() && state.switching == 0,
                "desktop update: channel selection is not ready"
            );
            ensure!(
                Self::downloaded(&state)
                    && !state.download_running
                    && Self::candidate(&state).as_deref() == Some(version),
                "desktop update: confirmed target is not ready"
            );
            state.install_running = true;
        }
        let _serial = self.install_lock.lock().await;
        let result = async {
            self.set_state(DesktopUpdateState {
                phase: DesktopUpdatePhase::Installing,
                version: Some(version.to_owned()),
                ..DesktopUpdateState::default()
            });
            match (self.before_restart)().await {
                Ok(false) => Ok(self.set_state(DesktopUpdateState {
                    phase: DesktopUpdatePhase::Ready,
                    version: Some(version.to_owned()),
                    ..DesktopUpdateState::default()
                })),
                Ok(true) => {
                    {
                        let state = self.lock();
                        Self::assert_live(&state)?;
                    }
                    self.lock().release = Release {
                        kind: ReleaseKind::HandedOff,
                        version: Some(version.to_owned()),
                    };
                    self.updater.quit_and_install(true, true)?;
                    Ok(self.state())
                }
                Err(error) => {
                    if self.state().phase == DesktopUpdatePhase::Error
                        && self.state().failed_operation == Some(DesktopUpdateOperation::Install)
                    {
                        Ok(self.state())
                    } else {
                        Ok(self.set_state(self.failure(&error, DesktopUpdateOperation::Install)))
                    }
                }
            }
        }
        .await;
        self.lock().install_running = false;
        result
    }

    /// Updater progress event bridge. The adapter invokes this exactly for the
    /// process-owned updater's download-progress event.
    pub fn handle_progress(&self, percent: f64) {
        let mut publish = None;
        {
            let state = self.lock();
            if state.download_generation == state.generation
                && state.download_running
                && !Self::downloaded(&state)
            {
                let percent = percent.clamp(0., 100.);
                publish = Some(DesktopUpdateState {
                    phase: if percent >= 100. {
                        DesktopUpdatePhase::Verifying
                    } else {
                        DesktopUpdatePhase::Downloading
                    },
                    version: Self::candidate(&state),
                    percent: Some(percent),
                    ..DesktopUpdateState::default()
                });
            }
        }
        if let Some(state) = publish {
            self.set_state(state);
        }
    }

    /// Updater downloaded event bridge, accepted only for the current candidate.
    pub fn handle_downloaded(&self, version: &str) {
        let mut state = self.lock();
        if state.download_generation == state.generation
            && state.download_running
            && Self::candidate(&state).as_deref() == Some(version)
        {
            state.release = Release {
                kind: ReleaseKind::Downloaded,
                version: Some(version.to_owned()),
            };
        }
    }

    /// Updater error event bridge. Check/download promises own their failures;
    /// installation can fail after quitAndInstall returns.
    pub fn handle_updater_error(&self, error: dsh_prelude::anyhow::Error) {
        if self.state().phase == DesktopUpdatePhase::Installing {
            self.set_state(self.failure(&error, DesktopUpdateOperation::Install));
        }
    }

    async fn do_check(&self) -> DesktopUpdateState {
        let generation = self.lock().generation;
        let result = async {
            {
                let state = self.lock();
                Self::assert_live(&state)?;
            }
            ensure!(
                (self.enabled)(),
                "desktop update: this application has no packaged update source"
            );
            let result = self.updater.check_for_updates().await?.ok_or_else(|| {
                dsh_prelude::anyhow::anyhow!("desktop update: no check result was returned")
            })?;
            if generation != self.lock().generation || self.lock().disposed {
                return Ok(self.state());
            }
            let version = result.update_info.version;
            ensure!(
                semver::Version::parse(version.strip_prefix('v').unwrap_or(&version)).is_ok(),
                "desktop update: feed version is invalid"
            );
            let current = (self.current_version)();
            let newer = semver::Version::parse(version.strip_prefix('v').unwrap_or(&version))
                .ok()
                .zip(semver::Version::parse(current.strip_prefix('v').unwrap_or(&current)).ok())
                .is_some_and(|(candidate, current)| candidate > current);
            let release = if result.is_update_available && newer {
                Release {
                    kind: ReleaseKind::Checked,
                    version: Some(version.clone()),
                }
            } else {
                Release::default()
            };
            {
                let mut state = self.lock();
                state.release = release;
                state.cancellation = result.cancellation_token;
            }
            let next = if Self::candidate(&self.lock()).is_none() {
                DesktopUpdateState {
                    phase: DesktopUpdatePhase::Idle,
                    ..DesktopUpdateState::default()
                }
            } else {
                DesktopUpdateState {
                    phase: DesktopUpdatePhase::Available,
                    version: Some(version),
                    ..DesktopUpdateState::default()
                }
            };
            Ok(self.set_state(next))
        }
        .await;
        match result {
            Ok(state) => state,
            Err(error) => {
                if generation != self.lock().generation || self.lock().disposed {
                    self.state()
                } else {
                    self.failure(&error, DesktopUpdateOperation::Check)
                }
            }
        }
    }

    /// Prevent pending library operations from publishing into closed UI.
    pub fn dispose(&self) {
        self.lock().disposed = true;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SwitchChannelResult {
    Applied,
    Unchanged,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn packaged_channel_defaults_to_nightly() {
        assert_eq!(
            desktop_update_channel(&json!({})).unwrap(),
            DesktopUpdateChannel::Nightly
        );
        assert_eq!(
            desktop_update_channel(&json!({"dshDesktopUpdateChannel":"stable"})).unwrap(),
            DesktopUpdateChannel::Stable
        );
        assert!(desktop_update_channel(&json!({"dshDesktopUpdateChannel":"beta"})).is_err());
    }

    #[test]
    fn filesystem_failure_details_are_structured() {
        let error = dsh_prelude::anyhow::Error::new(CodedUpdateError {
            code: "ENOSPC".into(),
            message: "no space".into(),
            path: Some("/tmp/update".into()),
            dest: None,
        });
        let (kind, details) = download_failure_details(&error);
        assert_eq!(kind, Some(DesktopUpdateDownloadFailure::Space));
        assert_eq!(details.as_deref(), Some("ENOSPC\nno space\n/tmp/update"));
    }
}
