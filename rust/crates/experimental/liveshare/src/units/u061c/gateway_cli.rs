//! Entry-point contract of the owner gateway worker.
//!
//! Behavior port of `owner-gateway/cli.ts`. The oracle worker is launched by the host
//! over a Node IPC channel and refuses to run without one. The native gateway worker is
//! spawned as a child process with its own framed stdio channel; the entry requirement
//! survives as the same loud failure: a gateway started without its owner channel exits
//! with exactly this error rather than serving nothing silently.

/// Failure the entry point raises when no owner worker IPC channel is present.
pub const GATEWAY_IPC_REQUIRED: &str = "Liveshare gateway requires the owner worker IPC channel";

/// Whether the gateway entry may run in this process.
///
/// The oracle checks `process.send`; the native port is handed the channel state by its
/// launcher, which owns the spawn. A missing channel is a launch defect, never a
/// configuration to recover from.
pub fn require_gateway_ipc(channel_present: bool) -> Result<(), String> {
    if channel_present {
        Ok(())
    } else {
        Err(GATEWAY_IPC_REQUIRED.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_channel_fails_loud_with_the_oracle_message() {
        assert_eq!(
            require_gateway_ipc(false),
            Err("Liveshare gateway requires the owner worker IPC channel".to_owned())
        );
        assert!(require_gateway_ipc(true).is_ok());
    }
}
