//! Static native browser shell composition manifest.
//!
//! The native artifact does not scan a filesystem or execute JavaScript import
//! side effects. Shell features are compiled in and listed here explicitly;
//! deployment-provided module graphs can extend or replace this table through
//! the same [`StaticCompositionManifest`] validator.

use std::rc::Rc;

use crate::chat_composition::ChatBrowserPlugin;
use crate::composition::{
    BrowserModuleRegistry, BrowserPluginModule, StaticCompositionManifest, StaticPluginRow,
};

pub const CHAT_PLUGIN_ID: &str = "@deepseek-ai/dsh-client-ui-chat";
pub const NATIVE_SHELL_MANIFEST_REV: &str = "native-shell/1";

/// Static manifest for shell features migrated behind browser slots in this lane.
///
/// The table is deliberately finite: activation memory grows only with rows in
/// this manifest and runtime slot declarations, never by scanning ambient modules.
pub fn native_shell_composition_manifest() -> StaticCompositionManifest {
    StaticCompositionManifest::new(
        NATIVE_SHELL_MANIFEST_REV,
        vec![StaticPluginRow::new(CHAT_PLUGIN_ID).injected(["slots"])],
    )
    .expect("static native shell manifest is acyclic and complete")
}

/// Module registry matching [`native_shell_composition_manifest`].
pub fn native_shell_module_registry() -> BrowserModuleRegistry {
    let mut registry = BrowserModuleRegistry::new();
    registry
        .register(
            CHAT_PLUGIN_ID,
            Rc::new(|| Ok(Rc::new(ChatBrowserPlugin::new()) as Rc<dyn BrowserPluginModule>)),
        )
        .expect("static native shell module registry has unique rows");
    registry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::{BrowserPluginComposition, static_manifest_activation_order};

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn native_shell_manifest_is_static_and_resolves_chat() {
        let manifest = native_shell_composition_manifest();
        assert_eq!(manifest.rev, NATIVE_SHELL_MANIFEST_REV);
        assert_eq!(
            static_manifest_activation_order(&manifest).unwrap(),
            [CHAT_PLUGIN_ID]
        );
        let registry = native_shell_module_registry();
        assert!(registry.factory(CHAT_PLUGIN_ID).is_some());
    }

    #[test]
    fn native_shell_manifest_activates_chat_as_a_slot_plugin() {
        block_on(async {
            let manifest = native_shell_composition_manifest();
            let registry = native_shell_module_registry();
            let mut composition = BrowserPluginComposition::new();
            let report = composition
                .activate_static_manifest(&manifest, &registry)
                .await
                .unwrap();
            assert_eq!(report.activated, [CHAT_PLUGIN_ID]);
            assert!(report.pending.is_empty());
            assert!(report.failed.is_empty());
            composition.dispose_all();
        });
    }
}
