//! Migration unit `u098b` — Cordis inventory state machine, run-card ownership
//! index, slot vocabulary, and the verbatim eight-language locale dictionaries.
//!
//! Mirrors the oracle files `inventory.ts`, `run-card-index.ts`, `slots.ts`,
//! `locales.ts` and `status.ts` of `packages/extensions/ui-cordis/src/client`.
//! The `apply` wiring of `index.ts` binds cross-lane services (slots, locale,
//! remote runner) that the GPUI host integrates elsewhere; the seams it needs
//! are documented in [`slots`].

pub mod inventory;
pub mod locales;
pub mod run_card_index;
pub mod slots;
pub mod status;

#[cfg(test)]
mod tests {
    use super::inventory::{CordisInventory, READ_FAILED_FALLBACK};
    use super::locales::{CordisLanguage, NS, cordis_keys};
    use super::run_card_index::{
        CordisRunCardPointer, CordisRunCardRegistry, cordis_tool_view_key,
    };
    use super::status::{CordisVisibleStatus, cordis_visible_status, package_of};
    use crate::units::u098a::{InventoryPackage, InventoryRow, LivePackage};
    use std::cell::Cell;
    use std::rc::Rc;

    fn row(plugin_id: &str, packages: Vec<InventoryPackage>) -> InventoryRow {
        InventoryRow {
            plugin_id: plugin_id.to_owned(),
            agent_id: "session-1".to_owned(),
            packages,
            current_package_id: None,
            active_run: None,
            removed: false,
        }
    }

    fn pkg(package_id: &str, has_client_half: bool) -> InventoryPackage {
        InventoryPackage {
            package_id: package_id.to_owned(),
            name: package_id.to_owned(),
            purpose: "testing".to_owned(),
            has_host_half: true,
            has_client_half,
        }
    }

    #[test]
    fn inventory_singleflight_and_settle() {
        let mut inventory = CordisInventory::new();
        assert_eq!(inventory.begin_refresh(), Some(0));
        // A second refresh while in flight is a no-op.
        assert_eq!(inventory.begin_refresh(), None);
        inventory.settle_read(0, vec![row("plug.a", vec![])]);
        assert!(inventory.snapshot().read);
        assert_eq!(inventory.snapshot().rows.len(), 1);
        assert_eq!(inventory.begin_refresh(), Some(0));
    }

    #[test]
    fn inventory_reset_discards_inflight_answer() {
        let mut inventory = CordisInventory::new();
        let generation = inventory.begin_refresh().unwrap();
        inventory.reset();
        assert_eq!(generation, 0);
        assert!(!inventory.snapshot().read);
        // The stale answer publishes nothing.
        inventory.settle_read(generation, vec![row("plug.a", vec![])]);
        assert!(inventory.snapshot().rows.is_empty());
        // The slot was freed by the reset, so a fresh read can start.
        assert_eq!(inventory.begin_refresh(), Some(1));
    }

    #[test]
    fn inventory_removed_rows_accrue_into_removed_set() {
        let mut inventory = CordisInventory::new();
        let generation = inventory.begin_refresh().unwrap();
        inventory.settle_read(
            generation,
            vec![row("plug.a", vec![]), row("plug.b", vec![])],
        );
        let generation = inventory.begin_refresh().unwrap();
        inventory.settle_read(generation, vec![row("plug.a", vec![])]);
        assert!(inventory.snapshot().removed.contains("plug.b"));
        assert!(!inventory.snapshot().removed.contains("plug.a"));
    }

    #[test]
    fn inventory_failed_read_keeps_rows_and_reports_error() {
        let mut inventory = CordisInventory::new();
        let generation = inventory.begin_refresh().unwrap();
        inventory.settle_read(generation, vec![row("plug.a", vec![])]);
        let generation = inventory.begin_refresh().unwrap();
        inventory.fail_read(generation, Some("boom".to_owned()));
        let snapshot = inventory.snapshot();
        assert_eq!(snapshot.rows.len(), 1);
        assert!(snapshot.read);
        assert_eq!(snapshot.error.as_deref(), Some("boom"));
    }

    #[test]
    fn inventory_non_error_failure_uses_fallback_text() {
        let mut inventory = CordisInventory::new();
        let generation = inventory.begin_refresh().unwrap();
        inventory.fail_read(generation, None);
        assert_eq!(
            inventory.snapshot().error.as_deref(),
            Some(READ_FAILED_FALLBACK)
        );
    }

    #[test]
    fn inventory_retire_drops_row_and_marks_removed() {
        let mut inventory = CordisInventory::new();
        let generation = inventory.begin_refresh().unwrap();
        inventory.settle_read(generation, vec![row("plug.a", vec![])]);
        inventory.retire("plug.a");
        assert!(inventory.snapshot().rows.is_empty());
        assert!(inventory.snapshot().removed.contains("plug.a"));
    }

    #[test]
    fn inventory_publish_notifies_listeners() {
        let mut inventory = CordisInventory::new();
        let count = Rc::new(Cell::new(0u32));
        let observed = Rc::clone(&count);
        inventory.subscribe(move || observed.set(observed.get() + 1));
        let generation = inventory.begin_refresh().unwrap();
        inventory.settle_read(generation, vec![]);
        inventory.retire("plug.x");
        inventory.reset();
        assert_eq!(count.get(), 3);
    }

    #[test]
    fn tool_view_key_format() {
        assert_eq!(cordis_tool_view_key("plug", "pack"), "plug.pack");
    }

    #[test]
    fn run_card_supersession_requires_greater_seq() {
        let mut registry = CordisRunCardRegistry::new();
        let store = registry.for_session("session-1");
        let pointer = |seq: u64, call: &str| CordisRunCardPointer {
            key: cordis_tool_view_key("plug", "pack"),
            call_id: call.to_owned(),
            seq,
            plugin_run_id: format!("run-{seq}"),
        };
        store.borrow_mut().observe(pointer(10, "call-a"));
        // Equal or lower sequences lose.
        store.borrow_mut().observe(pointer(10, "call-b"));
        store.borrow_mut().observe(pointer(9, "call-c"));
        assert_eq!(store.borrow().get("plug.pack").unwrap().call_id, "call-a");
        // A greater sequence supersedes.
        store.borrow_mut().observe(pointer(11, "call-d"));
        assert_eq!(store.borrow().get("plug.pack").unwrap().call_id, "call-d");
    }

    #[test]
    fn run_card_registry_shares_store_per_session() {
        let mut registry = CordisRunCardRegistry::new();
        let first = registry.for_session("session-1");
        let second = registry.for_session("session-1");
        let other = registry.for_session("session-2");
        assert!(Rc::ptr_eq(&first, &second));
        assert!(!Rc::ptr_eq(&first, &other));
    }

    #[test]
    fn visible_status_derivation() {
        let mut base = row("plug", vec![pkg("pack.h", false), pkg("pack.c", true)]);
        assert_eq!(
            cordis_visible_status(&base, "pack.h", &[]),
            CordisVisibleStatus::Idle
        );
        base.active_run = Some(("run-1".to_owned(), "pack.h".to_owned()));
        // No Client half: host activation alone is fully running.
        assert_eq!(
            cordis_visible_status(&base, "pack.h", &[]),
            CordisVisibleStatus::Running
        );
        base.active_run = Some(("run-1".to_owned(), "pack.c".to_owned()));
        assert_eq!(
            cordis_visible_status(&base, "pack.c", &[]),
            CordisVisibleStatus::ClientPending
        );
        let live = LivePackage {
            plugin_id: "plug".to_owned(),
            package_id: "pack.c".to_owned(),
            plugin_run_id: "run-1".to_owned(),
        };
        assert_eq!(
            cordis_visible_status(&base, "pack.c", &[live]),
            CordisVisibleStatus::Running
        );
        // A different package than the active run is idle.
        assert_eq!(
            cordis_visible_status(&base, "pack.h", &[]),
            CordisVisibleStatus::Idle
        );
        assert!(package_of(&base, "pack.c").is_some());
        assert!(package_of(&base, "pack.missing").is_none());
    }

    #[test]
    fn locales_namespace_and_key_parity() {
        assert_eq!(NS, "cordis");
        let keys = cordis_keys();
        assert_eq!(keys.len(), 51);
        for language in CordisLanguage::ALL {
            let dictionary = language.dictionary();
            assert_eq!(dictionary.len(), 51, "{}", language.tag());
            for key in &keys {
                assert!(
                    dictionary.contains_key(key),
                    "{} missing {key}",
                    language.tag()
                );
            }
        }
    }

    #[test]
    fn locales_verbatim_samples() {
        assert_eq!(
            CordisLanguage::En.t("panel.readFailed"),
            "Reading the plugin inventory failed: {message}"
        );
        assert_eq!(CordisLanguage::Zh.t("row.defineTitle"), "注册 Cordis 插件");
        assert_eq!(
            CordisLanguage::En.format("panel.readFailed", &[("message", "boom")]),
            "Reading the plugin inventory failed: boom"
        );
        // Unknown keys fall back to the empty string, missing translations to English.
        assert_eq!(CordisLanguage::Fr.t("no.such.key"), "");
    }

    #[test]
    fn language_resolution() {
        assert_eq!(CordisLanguage::from_language("zh-CN"), CordisLanguage::Zh);
        assert_eq!(CordisLanguage::from_language("pt-BR"), CordisLanguage::Pt);
        assert_eq!(CordisLanguage::from_language("xx"), CordisLanguage::En);
    }
}
