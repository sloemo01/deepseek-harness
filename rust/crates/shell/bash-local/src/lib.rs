//! Rust migration crate for `packages/shell/bash-local`.
//!
//! Implementation ownership during the migration is split by generated unit
//! directories. Integration passes are expected to replace this compatibility
//! layout with idiomatic crate modules after the behavior is available.

pub mod units;

use dsh_shell_shell::{ShellConfig, ShellExecutor};
use dsh_subprocess_subprocess_local::LocalExecutionProvider;
use std::sync::Arc;

pub fn local_bash(config: ShellConfig) -> ShellExecutor {
    ShellExecutor::new(config, Arc::new(LocalExecutionProvider), None)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use dsh_shell_shell::{ExpiryPolicy, ShellRequest};
    use dsh_subprocess_subprocess::StopReason;
    use std::io::ErrorKind;
    use std::time::Duration;

    #[tokio::test]
    async fn resolves_bounds_and_only_arms_requested_expiry() {
        let shell = local_bash(ShellConfig {
            program: "/bin/bash".into(),
            cwd: std::env::current_dir().unwrap(),
            timeout: Duration::from_millis(10),
            max_timeout: Duration::from_millis(20),
            output_limit: 64,
            drain_grace: Duration::from_secs(1),
            env: Default::default(),
        });
        let spec = shell
            .resolve(ShellRequest {
                command: "exec /bin/sleep 60".into(),
                timeout: Some(Duration::from_secs(1)),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(spec.timeout(), Duration::from_millis(20));
        let outcome =
            tokio::time::timeout(Duration::from_secs(5), shell.execute(spec).unwrap().wait())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(outcome.stopped, Some(StopReason::TimedOut));

        let spec = shell
            .resolve(ShellRequest {
                command: "printf ready; exec /bin/sleep 60".into(),
                on_expiry: ExpiryPolicy::None,
                ..Default::default()
            })
            .unwrap();
        let mut process = shell.execute(spec).unwrap();
        let mut events = process.take_events().unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap()
                .bytes,
            b"ready"
        );
        process.kill();
        let outcome = tokio::time::timeout(Duration::from_secs(5), process.wait())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.stopped, Some(StopReason::Killed));

        let spec = shell
            .resolve(ShellRequest {
                sandbox_policy: Some("workspace".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            shell.execute(spec).err().unwrap().kind(),
            ErrorKind::PermissionDenied
        );
    }
}
