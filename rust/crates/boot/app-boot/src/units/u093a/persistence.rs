//! Native session-persistence backend factories shipped with the Host.
//!
//! Loader entries use the oracle package names; the factories construct the
//! concrete backend plugin from its validated declarative config. Launcher
//! registries may still override either binding because boot installs these as
//! defaults rather than unconditional registrations.

use std::sync::Arc;

use dsh_cordis::Plugin;
use dsh_prelude::anyhow::Result;
use dsh_prelude::serde_json::Value;
use dsh_session_session_persistence_jsonl::units::u020b::JsonlSessionPersistencePlugin;
use dsh_session_session_persistence_sqlite::units::u027c::sqlite::SqliteSessionPersistencePlugin;
use dsh_vendor_loader::units::u101b::{NativeFactory, Registry};

struct JsonlFactory;

impl NativeFactory for JsonlFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(JsonlSessionPersistencePlugin::from_value(config)?))
    }
}

struct SqliteFactory;

impl NativeFactory for SqliteFactory {
    fn required_services(&self) -> &[String] {
        &[]
    }

    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(SqliteSessionPersistencePlugin::from_value(
            config,
        )?))
    }
}

/// Install the shipped persistence backend bindings without displacing a
/// launcher-supplied test or embedding override.
pub fn register_persistence_backends(registry: &mut Registry) {
    registry.register_default(
        JsonlSessionPersistencePlugin::PACKAGE_NAME,
        Arc::new(JsonlFactory),
    );
    registry.register_default(
        SqliteSessionPersistencePlugin::PACKAGE_NAME,
        Arc::new(SqliteFactory),
    );
}
