//! Direct Windows pipes and WSL subprocess streams for the same native protocol.
//!
//! Process/pipe wiring is owned by the integration layer over the subprocess and
//! transport facades; this module carries the exact argv construction, transport
//! selection, cleanup deadlines, and error text from `native-transport.ts`.

/// Transport selected from the resolved Host environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsTransport {
    Pipe,
    Stdio,
}

impl WindowsTransport {
    /// Exact transport selection from `apply`: WSL uses standard streams through
    /// Windows interoperation; native Windows connects to the named pipe directly.
    pub fn for_host(host: super::windows_host::WindowsHost) -> Self {
        match host {
            super::windows_host::WindowsHost::Wsl => Self::Stdio,
            super::windows_host::WindowsHost::Windows => Self::Pipe,
        }
    }
}

/// Bridge process argv in exact oracle order: the retained executable verifies the
/// runtime key again and bridges standard streams to the Windows desktop service.
pub fn bridge_argv(
    helper_path: &str,
    runtime_key: &str,
    connect_timeout_ms: u64,
    grace_ms: u64,
) -> Vec<String> {
    vec![
        helper_path.to_string(),
        "--bridge".to_string(),
        "--runtime-key".to_string(),
        runtime_key.to_string(),
        "--connect-timeout-ms".to_string(),
        connect_timeout_ms.to_string(),
        "--grace-ms".to_string(),
        grace_ms.to_string(),
    ]
}

/// Helper service argv in exact oracle order: one instance id per Host lease and the
/// executable digest the service verifies before admitting pipe connections.
pub fn serve_argv(
    helper_path: &str,
    instance_id: &str,
    runtime_key: &str,
    connect_timeout_ms: u64,
    grace_ms: u64,
) -> Vec<String> {
    vec![
        helper_path.to_string(),
        "--serve".to_string(),
        "--instance-id".to_string(),
        instance_id.to_string(),
        "--runtime-key".to_string(),
        runtime_key.to_string(),
        "--connect-timeout-ms".to_string(),
        connect_timeout_ms.to_string(),
        "--grace-ms".to_string(),
        grace_ms.to_string(),
    ]
}

/// Instance ids are UUIDs without dashes, matching `randomUUID().replaceAll('-', '')`.
pub fn new_instance_id() -> String {
    dsh_prelude::uuid::Uuid::new_v4()
        .to_string()
        .replace('-', "")
}

/// Error text when the bridge exits nonzero or on a signal during disposal.
pub fn bridge_exit_failure_message(exit_code: Option<i32>, signal: Option<&str>) -> String {
    let code = exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "null".to_string());
    let signal = signal.unwrap_or("null");
    format!("Windows bridge exited unsuccessfully ({code}, {signal})")
}

/// Error text when the bridge process range outlives its stdin closure past `graceMs`.
pub const BRIDGE_DID_NOT_EXIT: &str = "Windows bridge process did not exit";

/// Error text when the bridge fails before or during use, carrying collected stderr.
pub fn bridge_failed_message(diagnostic: &str) -> String {
    format!("Windows bridge failed: {diagnostic}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_argv_matches_the_oracle_order() {
        assert_eq!(
            bridge_argv("/fixture.exe", "digest", 5000, 3000),
            vec![
                "/fixture.exe",
                "--bridge",
                "--runtime-key",
                "digest",
                "--connect-timeout-ms",
                "5000",
                "--grace-ms",
                "3000",
            ]
        );
    }

    #[test]
    fn serve_argv_matches_the_oracle_order() {
        assert_eq!(
            serve_argv("/fixture.exe", "abc", "digest", 5000, 3000),
            vec![
                "/fixture.exe",
                "--serve",
                "--instance-id",
                "abc",
                "--runtime-key",
                "digest",
                "--connect-timeout-ms",
                "5000",
                "--grace-ms",
                "3000",
            ]
        );
    }

    #[test]
    fn instance_ids_are_undashed_uuids() {
        let id = new_instance_id();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn transport_selection_matches_host() {
        assert_eq!(
            WindowsTransport::for_host(super::super::windows_host::WindowsHost::Wsl),
            WindowsTransport::Stdio
        );
        assert_eq!(
            WindowsTransport::for_host(super::super::windows_host::WindowsHost::Windows),
            WindowsTransport::Pipe
        );
    }

    #[test]
    fn cleanup_messages_match_the_oracle() {
        assert_eq!(
            bridge_exit_failure_message(Some(1), None),
            "Windows bridge exited unsuccessfully (1, null)"
        );
        assert_eq!(
            bridge_exit_failure_message(None, Some("SIGTERM")),
            "Windows bridge exited unsuccessfully (null, SIGTERM)"
        );
    }
}
