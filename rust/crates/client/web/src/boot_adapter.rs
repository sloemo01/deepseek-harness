//! Adapter from exact web-boot orchestration to the static composition kernel.

use std::rc::Rc;

use dsh_ui_prelude::async_trait;

use crate::composition::{
    BrowserModuleRegistry, BrowserPluginComposition, StaticCompositionManifest, StaticPluginRow,
};
use crate::units::u143c::{
    BootPluginRow, ClientBootAdapter, EntryStateCallback, LoaderEntryProjection, LoaderEntryState,
};

const MAX_BOOT_WARNINGS: usize = 16;

/// Native fused Loader/module-system implementation used by `boot_client`.
///
/// The TypeScript implementation composes three foreign systems. In the native
/// static artifact those systems are one owned kernel: `install_loader` and
/// `install_module_loader` therefore install no separate foreign object, while
/// `start_entries` performs the real ordered imports and activations. The exact
/// boot ordering, audit, warning, and fatal-report policy remains in
/// `boot_client`.
pub struct StaticCompositionBootAdapter {
    composition: BrowserPluginComposition,
    registry: BrowserModuleRegistry,
    warnings: Vec<String>,
}

impl StaticCompositionBootAdapter {
    pub fn new(composition: BrowserPluginComposition, registry: BrowserModuleRegistry) -> Self {
        Self {
            composition,
            registry,
            warnings: Vec::new(),
        }
    }

    pub fn composition(&self) -> &BrowserPluginComposition {
        &self.composition
    }

    pub fn composition_mut(&mut self) -> &mut BrowserPluginComposition {
        &mut self.composition
    }

    /// Bounded warning memory for repeated boot attempts on one adapter.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

fn static_rows(rows: &[BootPluginRow]) -> Vec<StaticPluginRow> {
    rows.iter()
        .map(|row| {
            let mut static_row =
                StaticPluginRow::new(row.id.clone()).injected(row.inject.iter().cloned());
            static_row.immediately = row.immediately;
            static_row.config = row.config.clone();
            static_row
        })
        .collect()
}

#[async_trait(?Send)]
impl ClientBootAdapter for StaticCompositionBootAdapter {
    async fn install_loader(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn install_module_loader(&mut self) {}

    fn install_status_projection(&mut self, sink: EntryStateCallback) {
        self.composition
            .subscribe_entry_states(Rc::new(move |name, state| sink(name, state)));
    }

    async fn start_entries(&mut self, rows: &[BootPluginRow]) -> Result<(), String> {
        let manifest = StaticCompositionManifest::new("boot", static_rows(rows))?;
        self.composition
            .activate_static_manifest(&manifest, &self.registry)
            .await?;
        Ok(())
    }

    fn fiberless_entry_names(&self) -> Vec<String> {
        self.composition.fiberless_entry_names()
    }

    async fn await_loader(&mut self) -> Result<(), String> {
        // `activate_static_manifest` awaits each fiber and retries pending rows
        // after sibling activation, so control reaches this point only at quiescence.
        Ok(())
    }

    fn entries(&self) -> Vec<LoaderEntryProjection> {
        self.composition.loader_projections()
    }

    fn import_error(&self, name: &str) -> Option<String> {
        self.composition.import_error(name)
    }

    fn service_available(&self, name: &str) -> bool {
        self.composition.has_service(name)
    }

    fn warn(&mut self, message: &str) {
        while self.warnings.len() >= MAX_BOOT_WARNINGS {
            self.warnings.remove(0);
        }
        self.warnings.push(message.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell_manifest::{CHAT_PLUGIN_ID, native_shell_module_registry};
    use crate::units::u143c::{BootManifest, boot_client};
    use std::sync::{Arc, Mutex};

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn boot_client_composes_the_static_native_shell_manifest() {
        block_on(async {
            let mut adapter = StaticCompositionBootAdapter::new(
                BrowserPluginComposition::new(),
                native_shell_module_registry(),
            );
            let manifest = BootManifest {
                rev: "test".to_owned(),
                plugins: vec![BootPluginRow {
                    id: CHAT_PLUGIN_ID.to_owned(),
                    inject: vec!["slots".to_owned()],
                    immediately: false,
                    config: None,
                }],
            };
            let events = Arc::new(Mutex::new(Vec::new()));
            let sink_events = events.clone();
            boot_client(
                &mut adapter,
                &manifest,
                Arc::new(move |name, state| {
                    sink_events.lock().unwrap().push((name, state));
                }),
            )
            .await
            .unwrap();
            assert_eq!(adapter.composition().entries()[0].name, CHAT_PLUGIN_ID);
            assert!(events.lock().unwrap().iter().any(|(name, state)| {
                name == CHAT_PLUGIN_ID && *state == LoaderEntryState::Active
            }));
        });
    }
}
