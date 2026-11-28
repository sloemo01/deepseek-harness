//! Behavioral tests for the `EntryGroup`/`Group` port, derived from the
//! semantics of `vendor/loader/src/config/group.ts` and the loader test
//! expectations in `vendor/loader/tests` (reconciliation, removal ordering,
//! anonymous entries, validation rejection).

use super::*;
use dsh_prelude::{
    anyhow::{Result, bail},
    async_trait,
    serde_json::{Value, json},
    tokio,
};
use std::sync::{Arc, Mutex};

/// Records activations and disposals in order, and the options each
/// activation received.
#[derive(Default)]
struct Log {
    events: Vec<String>,
}

struct TestFiber {
    id: String,
    log: Arc<Mutex<Log>>,
}

#[async_trait]
impl EntryFiber for TestFiber {
    async fn dispose(self: Box<Self>) {
        self.log
            .lock()
            .unwrap()
            .events
            .push(format!("dispose:{}", self.id));
    }
}

struct TestDriver {
    log: Arc<Mutex<Log>>,
}

#[async_trait]
impl EntryDriver for TestDriver {
    async fn activate(&self, options: &Value) -> Result<Box<dyn EntryFiber>> {
        let name = options["name"].as_str().unwrap_or("?").to_owned();
        if name == "fail" {
            bail!("plugin failed to apply");
        }
        self.log
            .lock()
            .unwrap()
            .events
            .push(format!("activate:{name}"));
        Ok(Box::new(TestFiber {
            id: name,
            log: self.log.clone(),
        }))
    }

    fn resolve_disabled(&self, disabled: &Value) -> Result<bool> {
        resolve_static_disabled(disabled)
    }
}

fn fixture() -> (EntryGroup, Arc<Mutex<Log>>, Arc<Mutex<Vec<String>>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    let partial = Arc::new(Mutex::new(Vec::new()));
    let mut group = EntryGroup::root(Arc::new(TestDriver { log: log.clone() }));
    let sink = partial.clone();
    group.on_partial_dispose(Arc::new(move |event: PartialDispose| {
        sink.lock()
            .unwrap()
            .push(format!("partial:{}:{}", event.id, event.restart));
    }));
    (group, log, partial)
}

fn events(log: &Arc<Mutex<Log>>) -> Vec<String> {
    log.lock().unwrap().events.clone()
}

#[tokio::test]
async fn create_generates_and_injects_ids_into_the_callers_object() {
    let (mut group, log, _) = fixture();
    let mut options = json!({"name": "alpha"});
    let full = group.create(&mut options).await.unwrap();
    let id = options["id"].as_str().unwrap();
    assert_eq!(id.len(), 8);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(full, id);
    assert_eq!(events(&log), ["activate:alpha"]);
    assert!(group.tree().lock().unwrap().contains(id));
}

#[tokio::test]
async fn create_returns_full_id_with_tree_prefix() {
    let (mut group, _, _) = fixture();
    group = group.with_path_prefix("parent");
    let mut options = json!({"name": "alpha", "id": "child"});
    let full = group.create(&mut options).await.unwrap();
    assert_eq!(full, "parent:child");
}

#[tokio::test]
async fn create_replaces_an_existing_entry_under_the_same_id() {
    let (mut group, log, partial) = fixture();
    let mut first = json!({"name": "alpha", "id": "x"});
    group.create(&mut first).await.unwrap();
    let mut second = json!({"name": "beta", "id": "x"});
    group.create(&mut second).await.unwrap();
    assert_eq!(
        events(&log),
        ["activate:alpha", "dispose:alpha", "activate:beta"]
    );
    // The restart reports partial disposal with restart = true.
    assert_eq!(partial.lock().unwrap().as_slice(), ["partial:x:true"]);
}

#[tokio::test]
async fn create_rejects_invalid_options_and_disposes_the_registered_entry() {
    let (mut group, log, partial) = fixture();
    let mut first = json!({"name": "alpha", "id": "x"});
    group.create(&mut first).await.unwrap();
    // Same id, but `name` missing: validation rejects, the registered entry
    // is disposed, and partial-dispose reports restart = false.
    let mut invalid = json!({"id": "x"});
    let error = group.create(&mut invalid).await.unwrap_err();
    let validation = error.downcast_ref::<EntryValidationError>().unwrap();
    assert_eq!(validation.issues.len(), 1);
    assert_eq!(validation.issues[0].message, "name is required");
    assert_eq!(
        validation.message(),
        "invalid entry options:\n  - name is required (at name)"
    );
    assert_eq!(events(&log), ["activate:alpha", "dispose:alpha"]);
    assert_eq!(partial.lock().unwrap().as_slice(), ["partial:x:false"]);
    assert!(!group.tree().lock().unwrap().contains("x"));
}

#[tokio::test]
async fn rejection_without_id_neither_disposes_nor_looks_up_the_store() {
    let (mut group, log, partial) = fixture();
    let mut invalid = json!({"config": {}});
    let error = group.create(&mut invalid).await.unwrap_err();
    assert!(error.downcast_ref::<EntryValidationError>().is_some());
    assert!(events(&log).is_empty());
    assert!(partial.lock().unwrap().is_empty());
}

#[tokio::test]
async fn disabled_entries_are_not_activated() {
    let (mut group, log, _) = fixture();
    let mut options = json!({"name": "alpha", "id": "x", "disabled": true});
    group.create(&mut options).await.unwrap();
    assert!(events(&log).is_empty());
    // Re-enabling through replace activates the entry.
    let mut enabled = json!({"name": "alpha", "id": "x"});
    group.create(&mut enabled).await.unwrap();
    assert_eq!(events(&log), ["activate:alpha"]);
}

#[tokio::test]
async fn update_reconciles_created_updated_and_removed_entries() {
    let (mut group, log, partial) = fixture();
    group
        .update(vec![
            json!({"name": "alpha", "id": "a"}),
            json!({"name": "beta", "id": "b"}),
        ])
        .await;
    assert_eq!(events(&log), ["activate:alpha", "activate:beta"]);

    group
        .update(vec![
            json!({"name": "beta", "id": "b"}),
            json!({"name": "gamma", "id": "c"}),
        ])
        .await;
    assert_eq!(
        events(&log),
        [
            "activate:alpha",
            "activate:beta",
            // merged key order is [a, b, c]: a is removed first, then b is
            // replaced in place, then c is created
            "dispose:alpha",
            "dispose:beta",
            "activate:beta",
            "activate:gamma",
        ]
    );
    let partials = partial.lock().unwrap().clone();
    assert!(
        partials.contains(&"partial:b:true".to_owned()),
        "restart of b reported: {partials:?}"
    );
    assert!(
        partials.contains(&"partial:a:false".to_owned()),
        "removal of a reported: {partials:?}"
    );
}

#[tokio::test]
async fn update_assigns_generated_ids_to_data_entries() {
    let (mut group, _, _) = fixture();
    group.update(vec![json!({"name": "alpha"})]).await;
    let data = group.data();
    assert_eq!(data.len(), 1);
    let id = data[0]["id"].as_str().expect("id injected into data");
    assert_eq!(id.len(), 8);
    // Key sorting is visible on the shared object: id first, then name.
    let keys: Vec<&str> = data[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["id", "name"]);
}

#[tokio::test]
async fn anonymous_entries_are_recreated_on_every_update() {
    let (mut group, log, _) = fixture();
    group.update(vec![json!({"name": "alpha"})]).await;
    group.update(vec![json!({"name": "alpha"})]).await;
    // The anonymous key never matches the previous update's key: the entry
    // created before (keyed by its generated id in the old map) is removed,
    // and the new anonymous entry is created afresh.
    assert_eq!(
        events(&log),
        ["activate:alpha", "dispose:alpha", "activate:alpha"]
    );
}

#[tokio::test]
async fn falsy_config_elements_are_skipped_entirely() {
    let (mut group, log, _) = fixture();
    group
        .update(vec![Value::Null, json!(0), json!(false), json!("")])
        .await;
    assert!(events(&log).is_empty());
    assert!(group.tree().lock().unwrap().ids().is_empty());
}

#[tokio::test]
async fn truthy_non_object_elements_fail_validation_and_are_logged() {
    let (mut group, log, _) = fixture();
    group.update(vec![json!(true)]).await;
    // Validation rejects the entry before activation; the error is logged,
    // not propagated, so the update completes.
    assert!(events(&log).is_empty());
}

#[tokio::test]
async fn duplicate_ids_in_new_config_create_only_the_last() {
    let (mut group, log, _) = fixture();
    group
        .update(vec![
            json!({"name": "alpha", "id": "x"}),
            json!({"name": "beta", "id": "x"}),
        ])
        .await;
    assert_eq!(events(&log), ["activate:beta"]);
}

#[tokio::test]
async fn activation_failures_are_logged_not_propagated() {
    let (mut group, log, _) = fixture();
    group
        .update(vec![
            json!({"name": "fail", "id": "x"}),
            json!({"name": "alpha", "id": "y"}),
        ])
        .await;
    assert_eq!(events(&log), ["activate:alpha"]);
}

#[tokio::test]
async fn stop_disposes_everything_without_unlinking_data() {
    let (mut group, log, _) = fixture();
    group
        .update(vec![
            json!({"name": "alpha", "id": "a"}),
            json!({"name": "beta", "id": "b"}),
        ])
        .await;
    group.stop().await;
    assert_eq!(
        events(&log),
        [
            "activate:alpha",
            "activate:beta",
            "dispose:alpha",
            "dispose:beta"
        ]
    );
    // isDispose removals do not unlink: data still carries the options.
    assert_eq!(group.data().len(), 2);
    assert!(group.tree().lock().unwrap().ids().is_empty());
}

#[tokio::test]
async fn remove_unlinks_the_options_from_data() {
    let (mut group, _, _) = fixture();
    group
        .update(vec![json!({"name": "alpha", "id": "a"})])
        .await;
    group.remove("a", false).await;
    assert!(group.data().is_empty());
}

#[tokio::test]
async fn remove_ignores_entries_of_other_groups() {
    let (mut group, log, _) = fixture();
    group
        .update(vec![json!({"name": "alpha", "id": "a"})])
        .await;
    // A second group sharing the same tree must not remove the first
    // group's entry, mirroring the `entry.parent !== this` guard.
    let driver = Arc::new(TestDriver {
        log: Arc::new(Mutex::new(Log::default())),
    });
    let mut other = EntryGroup::new(group.tree(), driver);
    other.remove("a", false).await;
    assert!(group.tree().lock().unwrap().contains("a"));
    assert_eq!(events(&log), ["activate:alpha"]);
}

#[tokio::test]
async fn group_plugin_registers_stop_before_initial_update_and_stops_on_teardown() {
    use dsh_cordis::{Context, Plugin, Runtime};
    struct Probe {
        log: Arc<Mutex<Log>>,
    }
    #[async_trait]
    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }
        async fn apply(&self, ctx: &Context) -> Result<()> {
            let log = self.log.clone();
            ctx.effect(move || async move {
                log.lock().unwrap().events.push("effect:probe".into());
            })?;
            self.log.lock().unwrap().events.push("apply:probe".into());
            Ok(())
        }
    }

    struct ProbeResolver {
        log: Arc<Mutex<Log>>,
    }
    impl PluginResolver for ProbeResolver {
        fn resolve(&self, _name: &str, _options: &Value) -> Result<Arc<dyn Plugin>> {
            Ok(Arc::new(Probe {
                log: self.log.clone(),
            }))
        }
    }

    let log = Arc::new(Mutex::new(Log::default()));
    let driver = Arc::new(RuntimeDriver::new(Arc::new(ProbeResolver {
        log: log.clone(),
    })));
    let group = Group::new(
        vec![json!({"name": "probe", "id": "p"})],
        Arc::new(Mutex::new(super::group::TreeState::new())),
        driver,
    );
    let mut runtime = Runtime::new();
    runtime.mount(&group).await.unwrap();
    assert_eq!(events(&log), ["apply:probe"]);
    runtime.shutdown().await;
    // Teardown order: the group's stop disposer unwinds before the probe's
    // own effect because stop disposes the entry runtime that owns it.
    let events = events(&log);
    assert_eq!(events, ["apply:probe", "effect:probe"], "{events:?}");
}

#[test]
fn validation_error_formats_match_upstream() {
    use dsh_cordis::js_bridge::ValidationIssue;
    let error = EntryValidationError::new(vec![
        ValidationIssue {
            message: "name is required".into(),
            path: vec!["name".into()],
        },
        ValidationIssue {
            message: "entry must be an object".into(),
            path: vec![],
        },
    ]);
    assert_eq!(
        error.message(),
        "invalid entry options:\n  - name is required (at name)\n  - entry must be an object"
    );
}

#[test]
fn format_helpers_match_upstream_output() {
    let location = SourceLocation {
        filename: "cordis.yml".into(),
        line: 3,
        column: 5,
    };
    assert_eq!(format_location(&location), "cordis.yml:3:5");
    assert_eq!(
        format_issue("name is required", Some(&location), Some("name")),
        "  - name is required (at name, cordis.yml:3:5)"
    );
    assert_eq!(
        format_issue("entry must be an object", None, None),
        "  - entry must be an object"
    );
}

#[tokio::test]
async fn runtime_driver_activates_nested_group_entries_in_the_same_tree() {
    use dsh_cordis::{Context, Plugin, Runtime};
    struct Probe {
        log: Arc<Mutex<Log>>,
    }
    #[async_trait]
    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }
        async fn apply(&self, ctx: &Context) -> Result<()> {
            let log = self.log.clone();
            ctx.effect(move || async move {
                log.lock().unwrap().events.push("effect:probe".into());
            })?;
            self.log.lock().unwrap().events.push("apply:probe".into());
            Ok(())
        }
    }
    struct ProbeResolver {
        log: Arc<Mutex<Log>>,
    }
    impl PluginResolver for ProbeResolver {
        fn resolve(&self, _name: &str, _options: &Value) -> Result<Arc<dyn Plugin>> {
            Ok(Arc::new(Probe {
                log: self.log.clone(),
            }))
        }
    }

    let log = Arc::new(Mutex::new(Log::default()));
    let tree = Arc::new(Mutex::new(super::group::TreeState::new()));
    let driver = Arc::new(
        RuntimeDriver::new(Arc::new(ProbeResolver { log: log.clone() })).with_tree(tree.clone()),
    );
    // A root group whose only entry is itself a nested group carrying one
    // probe entry.
    let mut root = EntryGroup::new(tree.clone(), driver);
    root.update(vec![json!({
        "id": "nested",
        "name": "group",
        "group": true,
        "config": [{"id": "leaf", "name": "probe"}],
    })])
    .await;
    assert_eq!(events(&log), ["apply:probe"]);
    // Both entries register in the same tree store, as upstream nested
    // groups share their owning entry's tree.
    let mut ids = tree.lock().unwrap().ids();
    ids.sort();
    assert_eq!(ids, ["leaf", "nested"]);

    // Teardown of the root unwinds the nested group and the leaf probe.
    root.stop().await;
    assert_eq!(events(&log), ["apply:probe", "effect:probe"]);
    assert!(tree.lock().unwrap().ids().is_empty());
    let _ = Runtime::new();
}
