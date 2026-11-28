//! Adaptive chooser composition: resolves the host's situation once at boot
//! and mounts the matching interaction — `native` or `browse` — as real Loader
//! entries in the in-memory root tree. Each interaction is a pair: the Host
//! backend serving the seam capability and the client surface occupying
//! ui-workspace's directory-flow holes. Both arrive as ordinary entries, so
//! one resolved choice swaps both faces.
//!
//! Behavior port of `packages/host/directory-picker-auto/src/index.ts`.

use dsh_prelude::anyhow::{self, anyhow};

use super::facades::DirectoryPickerLoader;
use super::probe::{can_execute, has_linux_chooser_binary};
use super::resolve::{
    DirectoryPickerBackendKind, DirectoryPickerEnv, DirectoryPickerHostFacts, HostPlatform,
    launched_through_ssh, resolve_directory_picker_backend,
};

/// Cordis plugin name.
pub const NAME: &str = "directory-picker-auto";

/// Host backend package per resolved kind — fixed composition vocabulary, not
/// a tunable. Exported because the reference is a runtime string the static
/// config gate cannot see in a yml row: the config verifier requires every app
/// composing this chooser to declare both values as dependencies.
pub fn backend_package(kind: DirectoryPickerBackendKind) -> &'static str {
    match kind {
        DirectoryPickerBackendKind::Native => "@deepseek-ai/dsh-host-directory-picker-native",
        DirectoryPickerBackendKind::Browse => "@deepseek-ai/dsh-host-directory-picker-browse",
    }
}

/// Client surface package per resolved kind, mounted with its backend so one
/// resolved interaction still composes both faces. Declared as dependencies by
/// every composing app for the same reason as [`backend_package`].
pub fn surface_package(kind: DirectoryPickerBackendKind) -> &'static str {
    match kind {
        DirectoryPickerBackendKind::Native => "@deepseek-ai/dsh-client-ui-directory-picker-native",
        DirectoryPickerBackendKind::Browse => "@deepseek-ai/dsh-client-ui-directory-picker-browse",
    }
}

/// Sample every host fact exactly once at boot, mirroring the oracle's
/// `apply` prelude.
///
/// * `bind_host` — the effective webserver bind address (`webServer.host`;
///   INTEGRATION POINT: `dsh-host-webserver`, unit `u007c`).
/// * `allows_remote_authorities` — the Connection trust policy
///   (`connection.allowsRemoteAuthorities`; INTEGRATION POINT:
///   `dsh-client-connection`).
/// * `process_layer` — the launch-environment snapshot's process-layer-only
///   lookup, the only layer SSH markers may come from (see
///   [`launched_through_ssh`]).
/// * `env` — the raw process environment lookup (`std::env::var` in
///   production); DISPLAY/WAYLAND_DISPLAY and PATH read from the flattened
///   environment in the oracle, not the layered snapshot.
pub fn sample_host_facts(
    bind_host: impl Into<String>,
    allows_remote_authorities: bool,
    process_layer: impl Fn(&str) -> Option<String>,
    env: impl Fn(&str) -> Option<String>,
) -> DirectoryPickerHostFacts {
    DirectoryPickerHostFacts {
        bind_host: bind_host.into(),
        allows_remote_authorities,
        platform: HostPlatform::current(),
        ssh: launched_through_ssh(process_layer),
        env: DirectoryPickerEnv {
            display: env("DISPLAY"),
            wayland_display: env("WAYLAND_DISPLAY"),
        },
        linux_chooser: has_linux_chooser_binary(env("PATH").as_deref(), can_execute),
    }
}

/// The mounted interaction: the Loader entry ids of backend then surface, in
/// creation order. Disposal mirrors the oracle effect's disposer — see
/// [`MountedInteraction::unmount`].
#[derive(Clone, Debug)]
pub struct MountedInteraction {
    ids: Vec<String>,
}

impl MountedInteraction {
    /// The created entry ids in creation order (backend first, surface second).
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// Remove both entries, joining their fibers' teardown: unloading the
    /// chooser returns only after both faces of the mounted interaction (and
    /// their dependents) quiesced.
    ///
    /// Mirrors the oracle's `unmount`: entries are removed in reverse creation
    /// order, an entry tree teardown already removed is skipped with nothing
    /// left to await, each live fiber's disposal is captured before the entry
    /// leaves the tree, and the join settles after the removal.
    pub async fn unmount<L: DirectoryPickerLoader + ?Sized>(self, loader: &L) {
        unmount_entries(loader, &self.ids).await;
    }
}

/// Remove entries in reverse creation order, skipping entries already gone.
async fn unmount_entries<L: DirectoryPickerLoader + ?Sized>(loader: &L, ids: &[String]) {
    for id in ids.iter().rev() {
        // Tree teardown (group.stop) can have removed the entry already;
        // nothing is left to unmount or await then.
        if !loader.contains(id) {
            continue;
        }
        let fiber = loader.fiber(id);
        // The oracle initiates the disposal before the removal and awaits it
        // after: `disposal = entry.fiber?.dispose(); remove(id); await
        // disposal`. Rust futures are lazy, so the captured disposal is
        // constructed before the removal here and driven after it.
        let disposal = fiber.as_ref().map(|fiber| fiber.dispose());
        loader.remove(id);
        if let Some(disposal) = disposal {
            disposal.await;
        }
    }
}

/// Resolve the interaction from the sampled facts and mount its backend and
/// surface as Loader entries. The backend lands first: the surface's browser
/// half drives the capability the backend registers.
///
/// Failure behavior mirrors the oracle: setup owns the entries it created
/// until it returns the mount, so a failure part-way unmounts what was
/// created — leaving the backend mounted would make a retry collide with its
/// own `directoryPicker` registration.
pub async fn apply<L: DirectoryPickerLoader + ?Sized>(
    loader: &L,
    facts: &DirectoryPickerHostFacts,
) -> anyhow::Result<MountedInteraction> {
    let backend = resolve_directory_picker_backend(facts);
    let mut ids: Vec<String> = Vec::new();
    let mut failure: Option<anyhow::Error> = None;
    for name in [backend_package(backend), surface_package(backend)] {
        // The id joins the owned set the moment create resolves — before the
        // fiber check and load join — so a failing surface entry is unmounted
        // with the backend, exactly as the oracle's `ids.push` ordering.
        match loader.create(name).await {
            Err(cause) => {
                failure = Some(cause);
                break;
            }
            Ok(id) => {
                ids.push(id.clone());
                let step = async {
                    let Some(fiber) = loader.fiber(&id) else {
                        return Err(anyhow!("directory-picker-auto: failed to load {name}"));
                    };
                    fiber.await_load().await
                };
                if let Err(cause) = step.await {
                    failure = Some(cause);
                    break;
                }
            }
        }
    }
    if let Some(cause) = failure {
        unmount_entries(loader, &ids).await;
        return Err(cause);
    }
    Ok(MountedInteraction { ids })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u005b::facades::{BoxedResultFuture, BoxedVoidFuture, EntryFiber};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// In-memory Loader stand-in implementing the facade over shared state, so
    /// created fibers record their disposal into the same operation log.
    struct SharedLoader {
        state: Arc<Mutex<FakeState>>,
    }

    #[derive(Default)]
    struct FakeState {
        entries: HashMap<String, FakeEntry>,
        /// Operation log: `create:<name>`, `dispose:<id>`, `remove:<id>`.
        log: Vec<String>,
        next_id: usize,
        /// Packages whose entries never carry a fiber.
        fiberless: Vec<String>,
        /// Packages whose fiber load fails.
        failing: Vec<String>,
    }

    struct FakeEntry {
        fiber: Option<Arc<FakeFiber>>,
    }

    struct FakeFiber {
        id: String,
        fails: bool,
        state: std::sync::Weak<Mutex<FakeState>>,
    }

    impl EntryFiber for FakeFiber {
        fn await_load(&self) -> BoxedResultFuture<()> {
            let fails = self.fails;
            Box::pin(async move {
                if fails {
                    Err(anyhow!("surface import failed"))
                } else {
                    Ok(())
                }
            })
        }

        fn dispose(&self) -> BoxedVoidFuture {
            // Teardown initiates at call time (the facade contract), so the
            // log records `dispose` before the removal even though the join
            // settles after it.
            if let Some(state) = self.state.upgrade() {
                state
                    .lock()
                    .unwrap()
                    .log
                    .push(format!("dispose:{}", self.id));
            }
            Box::pin(async move {})
        }
    }

    impl SharedLoader {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Arc::new(Mutex::new(FakeState::default())),
            })
        }

        fn with_fiberless(self: &Arc<Self>, package: &str) -> Arc<Self> {
            self.state
                .lock()
                .unwrap()
                .fiberless
                .push(package.to_string());
            self.clone()
        }

        fn with_failing(self: &Arc<Self>, package: &str) -> Arc<Self> {
            self.state.lock().unwrap().failing.push(package.to_string());
            self.clone()
        }

        fn log(&self) -> Vec<String> {
            self.state.lock().unwrap().log.clone()
        }

        fn entry_count(&self) -> usize {
            self.state.lock().unwrap().entries.len()
        }
    }

    impl DirectoryPickerLoader for SharedLoader {
        fn create(&self, name: &str) -> BoxedResultFuture<String> {
            let name = name.to_string();
            let state = self.state.clone();
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.log.push(format!("create:{name}"));
                guard.next_id += 1;
                let id = format!("entry-{}", guard.next_id);
                let fiber = if guard.fiberless.iter().any(|package| package == &name) {
                    None
                } else {
                    Some(Arc::new(FakeFiber {
                        id: id.clone(),
                        fails: guard.failing.iter().any(|package| package == &name),
                        state: Arc::downgrade(&state),
                    }))
                };
                guard.entries.insert(id.clone(), FakeEntry { fiber });
                drop(guard);
                Ok(id)
            })
        }

        fn contains(&self, id: &str) -> bool {
            self.state.lock().unwrap().entries.contains_key(id)
        }

        fn fiber(&self, id: &str) -> Option<Arc<dyn EntryFiber>> {
            self.state
                .lock()
                .unwrap()
                .entries
                .get(id)
                .and_then(|entry| entry.fiber.clone())
                .map(|fiber| fiber as Arc<dyn EntryFiber>)
        }

        fn remove(&self, id: &str) {
            let mut state = self.state.lock().unwrap();
            state.log.push(format!("remove:{id}"));
            state.entries.remove(id);
        }
    }

    fn native_facts() -> DirectoryPickerHostFacts {
        DirectoryPickerHostFacts {
            bind_host: "127.0.0.1".to_string(),
            allows_remote_authorities: false,
            platform: HostPlatform::Darwin,
            ssh: false,
            env: DirectoryPickerEnv::default(),
            linux_chooser: false,
        }
    }

    #[test]
    fn package_vocabulary_matches_the_oracle() {
        assert_eq!(
            backend_package(DirectoryPickerBackendKind::Native),
            "@deepseek-ai/dsh-host-directory-picker-native"
        );
        assert_eq!(
            backend_package(DirectoryPickerBackendKind::Browse),
            "@deepseek-ai/dsh-host-directory-picker-browse"
        );
        assert_eq!(
            surface_package(DirectoryPickerBackendKind::Native),
            "@deepseek-ai/dsh-client-ui-directory-picker-native"
        );
        assert_eq!(
            surface_package(DirectoryPickerBackendKind::Browse),
            "@deepseek-ai/dsh-client-ui-directory-picker-browse"
        );
    }

    #[tokio::test]
    async fn mounts_backend_then_surface_in_order() {
        let loader = SharedLoader::new();
        let mounted = apply(loader.as_ref(), &native_facts()).await.unwrap();
        assert_eq!(mounted.ids().len(), 2);
        assert_eq!(
            loader.log(),
            vec![
                format!(
                    "create:{}",
                    backend_package(DirectoryPickerBackendKind::Native)
                ),
                format!(
                    "create:{}",
                    surface_package(DirectoryPickerBackendKind::Native)
                ),
            ]
        );
    }

    #[tokio::test]
    async fn browse_facts_mount_the_browse_interaction() {
        let loader = SharedLoader::new();
        let facts = DirectoryPickerHostFacts {
            ssh: true,
            ..native_facts()
        };
        let mounted = apply(loader.as_ref(), &facts).await.unwrap();
        assert_eq!(mounted.ids().len(), 2);
        assert_eq!(
            loader.log(),
            vec![
                format!(
                    "create:{}",
                    backend_package(DirectoryPickerBackendKind::Browse)
                ),
                format!(
                    "create:{}",
                    surface_package(DirectoryPickerBackendKind::Browse)
                ),
            ]
        );
    }

    #[tokio::test]
    async fn unmount_removes_entries_in_reverse_order_joining_disposal() {
        let loader = SharedLoader::new();
        let mounted = apply(loader.as_ref(), &native_facts()).await.unwrap();
        let backend_id = mounted.ids()[0].clone();
        let surface_id = mounted.ids()[1].clone();
        mounted.unmount(loader.as_ref()).await;
        assert_eq!(
            loader.log()[2..],
            vec![
                format!("dispose:{surface_id}"),
                format!("remove:{surface_id}"),
                format!("dispose:{backend_id}"),
                format!("remove:{backend_id}"),
            ]
        );
        assert_eq!(loader.entry_count(), 0);
    }

    #[tokio::test]
    async fn fiberless_entry_fails_with_the_oracle_message_and_unmounts_the_backend() {
        let loader = SharedLoader::new();
        let loader = loader.with_fiberless(surface_package(DirectoryPickerBackendKind::Native));
        let result = apply(loader.as_ref(), &native_facts()).await;
        let error = result.err().expect("fiberless surface must fail the mount");
        assert_eq!(
            error.to_string(),
            format!(
                "directory-picker-auto: failed to load {}",
                surface_package(DirectoryPickerBackendKind::Native)
            )
        );
        // The backend entry created first was unmounted, so a retry cannot
        // collide with its own registration.
        assert_eq!(loader.entry_count(), 0);
    }

    #[tokio::test]
    async fn failing_surface_load_unmounts_the_backend_and_propagates() {
        let loader = SharedLoader::new();
        let loader = loader.with_failing(surface_package(DirectoryPickerBackendKind::Native));
        let result = apply(loader.as_ref(), &native_facts()).await;
        let error = result.err().expect("failing surface must fail the mount");
        assert_eq!(error.to_string(), "surface import failed");
        assert_eq!(loader.entry_count(), 0);
    }

    #[tokio::test]
    async fn unmount_skips_entries_tree_teardown_already_removed() {
        let loader = SharedLoader::new();
        let mounted = apply(loader.as_ref(), &native_facts()).await.unwrap();
        let backend_id = mounted.ids()[0].clone();
        // Simulate group.stop removing the surface row before disposal.
        let surface_id = mounted.ids()[1].clone();
        DirectoryPickerLoader::remove(loader.as_ref(), &surface_id);
        let logged = loader.log().len();
        mounted.unmount(loader.as_ref()).await;
        // Only the backend disposal/remove joins; nothing happens for the
        // already-gone surface.
        assert_eq!(
            loader.log()[logged..],
            vec![
                format!("dispose:{backend_id}"),
                format!("remove:{backend_id}")
            ]
        );
        assert_eq!(loader.entry_count(), 0);
    }
}
