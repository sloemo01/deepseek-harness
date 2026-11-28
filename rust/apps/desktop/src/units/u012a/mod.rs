//! Native Desktop activation, window decisions, update policy, and update UI.

mod assets;
mod mandatory_frame;
mod update_dialog;
mod updates;
mod window;

pub use assets::{
    UPDATE_CLOSE_ASSET, UPDATE_CLOSE_SVG, UPDATE_SPINNER_ASSET, UPDATE_SPINNER_SVG,
    UpdateDialogAssets,
};
pub use dsh_host::control::DESKTOP_HOST_PROTOCOL_VERSION;
pub use dsh_host::instance::{Activation, DEEP_LINK_SCHEME, deep_link};
pub use mandatory_frame::{
    MANDATORY_ACTION_MESSAGE, MANDATORY_CONNECT_MESSAGE, MANDATORY_FRAME_ORIGIN,
    MANDATORY_RESULT_MESSAGE, MANDATORY_STATE_MESSAGE, MandatoryActionError,
    MandatoryActionPostError, MandatoryActionRequest, MandatoryActionResult, MandatoryConnectProof,
    MandatoryFramePort, MandatoryUpdateAction, MandatoryUpdateFrame,
};
pub use update_dialog::{
    UpdateDialog, UpdateDialogApplyOutcome, UpdateDialogInteraction, UpdateDialogResponse,
    UpdateDialogView,
};
pub use updates::*;
pub use window::*;

use dsh_host::supervisor::{BackendController, BackendState, HostReady, ProcessBackend};
use std::{
    io,
    path::{Path, PathBuf},
};

pub fn instance_directory(
    override_directory: Option<PathBuf>,
    user_home: &Path,
    state_home: Option<PathBuf>,
) -> PathBuf {
    if let Some(directory) = override_directory {
        return directory;
    }
    if cfg!(target_os = "macos") {
        user_home.join("Library/Application Support/dsh-gpui")
    } else {
        state_home
            .unwrap_or_else(|| user_home.join(".local/state"))
            .join("dsh-gpui")
    }
}

#[cfg(unix)]
pub fn claim_instance(directory: &Path) -> io::Result<dsh_host::instance::Claim> {
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match dsh_host::instance::claim(directory, &Activation::Focus) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) && Instant::now() < deadline =>
            {
                // A simultaneous owner may have locked its profile before binding the socket.
                thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

#[cfg(not(unix))]
pub fn claim_instance(_directory: &Path) -> io::Result<dsh_host::instance::Claim> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "desktop single-instance transport is unavailable",
    ))
}

/// The current ready Host may be handed to an installer only after its acknowledged
/// graceful exit. The shell is responsible for gating new starts during this call.
pub async fn stop_for_install(
    controller: &BackendController<ProcessBackend>,
) -> dsh_prelude::anyhow::Result<()> {
    use dsh_host::control::UpdateTaskAction;
    use dsh_prelude::anyhow::{anyhow, bail, ensure};
    ensure!(
        matches!(controller.state(), BackendState::Ready { .. }),
        "desktop Host is not ready for an update"
    );
    let (generation, host) = controller
        .host()
        .ok_or_else(|| anyhow!("desktop Host generation ended"))?;
    let process = host
        .process()
        .ok_or_else(|| anyhow!("desktop Host process is unavailable"))?;
    let admission = process.update_tasks(UpdateTaskAction::Lock).await;
    if !matches!(admission, Ok(false))
        || controller
            .host()
            .is_none_or(|(current, _)| generation != current)
    {
        let unlocked = process.update_tasks(UpdateTaskAction::Unlock).await;
        if let Err(error) = unlocked {
            bail!("desktop update: could not reopen admission for the Host: {error}");
        }
        if admission? {
            bail!("desktop update: the Host is running tasks");
        }
        bail!("desktop update: the Host generation changed");
    }
    process.stop(true).await?;
    controller.close().await?;
    Ok(())
}

/// Resolve a ready control generation without taking ownership of the supervisor.
pub async fn ready_host(controller: &BackendController<ProcessBackend>) -> Option<HostReady> {
    if !matches!(controller.state(), BackendState::Ready { .. }) {
        return None;
    }
    let (generation, host) = controller.host()?;
    let ready = host.process()?.ready().await.ok()?;
    (controller.host()?.0 == generation && matches!(controller.state(), BackendState::Ready { .. }))
        .then_some(ready)
}
