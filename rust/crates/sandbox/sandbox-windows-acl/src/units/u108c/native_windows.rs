//! Native Windows construction/entry adapters.
//!
//! These functions are the integration surface replacing the TypeScript
//! package's hidden global Koffi binding resolution. They inject the stateless
//! native backend explicitly while preserving the same runtime behavior.

use super::super::u108b::AclResult;
use super::super::u108b::windows_backend::WindowsBackend;
use super::runner_runtime::run_runner;
use super::sandbox::{AclSandbox, AclSandboxOptions};
use super::write_grant::AclWriteGrant;

/// Construct a sandbox backed by the real Win32 implementation.
pub fn native_sandbox(options: AclSandboxOptions) -> AclResult<AclSandbox<WindowsBackend>> {
    AclSandbox::new(options, WindowsBackend::new())
}

/// Construct a provider-lifetime write grant backed by the real Win32 implementation.
pub fn native_write_grant(
    write_sid: impl Into<String>,
) -> AclResult<AclWriteGrant<WindowsBackend>> {
    AclWriteGrant::create(write_sid, WindowsBackend::new())
}

/// Run the native runner for argv entries after the executable name. This is
/// the native-exe replacement entry contract; embedders pass the same
/// `--workspace ... -- <command>` vector the TypeScript runner receives after
/// its script name.
pub fn run_runner_native(raw_args: &[String]) -> u32 {
    run_runner(raw_args, WindowsBackend::new())
}
