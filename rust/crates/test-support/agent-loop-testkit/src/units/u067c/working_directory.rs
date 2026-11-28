//! Fixed directory collaborator for consumer-only tests with structural Agent
//! stubs.
//!
//! Ported from `packages/test-support/agent-loop-testkit/src/working-directory-fixture.ts`.
//! The fixture performs no filesystem checks and records no durable changes.

use std::sync::Arc;

use dsh_cordis::{Context, ContextError};
use dsh_core::session_header::SessionHeader;

/// Cordis service key under which the fixture is published.
pub const WORKING_DIRECTORY_SERVICE_KEY: &str = "workingDirectory";

/// Fixed working-directory values for tests that do not exercise the real
/// directory owner.
#[derive(Debug, Clone)]
pub struct WorkingDirectoryFixture {
    default_directory: String,
}

impl WorkingDirectoryFixture {
    /// The fallback for fixtures without a Session directory.
    pub fn default_directory(&self) -> &str {
        &self.default_directory
    }

    /// Resolve the Session directory: the header `cwd` when present, else the
    /// fixture default.
    pub fn get(&self, header: &SessionHeader) -> String {
        header
            .cwd
            .clone()
            .unwrap_or_else(|| self.default_directory.clone())
    }

    /// Resolve the same fixed value as [`WorkingDirectoryFixture::get`]
    /// without filesystem checks or durable changes.
    pub async fn ensure(&self, header: &SessionHeader) -> String {
        self.get(header)
    }
}

/// Supply fixed directory values without filesystem checks or durable changes.
///
/// When `default_directory` is `None`, the process working directory is the
/// fallback, matching the oracle's `process.cwd()` default. Returns the
/// context's service-occupancy error when `workingDirectory` is already
/// provided.
pub fn provide_working_directory_fixture(
    ctx: &Context,
    default_directory: Option<String>,
) -> Result<(), ContextError> {
    let default_directory = match default_directory {
        Some(directory) => directory,
        None => std::env::current_dir()
            .expect("process working directory")
            .to_string_lossy()
            .into_owned(),
    };
    ctx.provide(
        WORKING_DIRECTORY_SERVICE_KEY,
        Arc::new(WorkingDirectoryFixture { default_directory }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;

    fn header(cwd: Option<&str>) -> SessionHeader {
        SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from("fixture-session"),
            created_at: 1_700_000_000_000,
            is_seeded: false,
            cwd: cwd.map(str::to_owned),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    #[test]
    fn get_prefers_the_session_directory() {
        let fixture = WorkingDirectoryFixture {
            default_directory: "/fallback".to_owned(),
        };
        assert_eq!(fixture.get(&header(Some("/session"))), "/session");
        assert_eq!(fixture.get(&header(None)), "/fallback");
    }

    #[tokio::test]
    async fn ensure_resolves_the_same_fixed_value() {
        let fixture = WorkingDirectoryFixture {
            default_directory: "/fallback".to_owned(),
        };
        assert_eq!(fixture.ensure(&header(Some("/session"))).await, "/session");
        assert_eq!(fixture.ensure(&header(None)).await, "/fallback");
    }

    #[tokio::test]
    async fn provide_publishes_the_fixture_under_the_oracle_key() {
        let mut runtime = dsh_cordis::Runtime::new();
        struct Provider;
        #[dsh_prelude::async_trait]
        impl dsh_cordis::Plugin for Provider {
            fn name(&self) -> &'static str {
                "provider"
            }
            async fn apply(&self, ctx: &Context) -> anyhow::Result<()> {
                provide_working_directory_fixture(ctx, Some("/fixture-default".to_owned()))?;
                Ok(())
            }
        }
        runtime.mount(&Provider).await.unwrap();
        let fixture = runtime
            .get::<WorkingDirectoryFixture>(WORKING_DIRECTORY_SERVICE_KEY)
            .expect("fixture published");
        assert_eq!(fixture.default_directory(), "/fixture-default");
        assert_eq!(fixture.get(&header(None)), "/fixture-default");
        runtime.shutdown().await;
    }
}
