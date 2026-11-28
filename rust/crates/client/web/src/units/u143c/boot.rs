//! Native web boot orchestration.
//!
//! The TypeScript shell composes three foreign systems: the module table, the
//! Cordis Loader, and the UI renderer. Those owners remain outside this migration
//! unit, so this module implements the shell's exact ordering, filtering, warning,
//! failure, and disposal policy against narrow structural ports.

use std::fmt::Display;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::webclient::{BrowserApp, BrowserClientComposition, BrowserCompositionStatus};
use dsh_ui_prelude::{async_trait, futures::future::join_all, serde_json::Value};

use super::{
    EntriesAudit, LoaderEntryProjection, LoaderEntryState, Progress, State, audit_entries,
};

/// Entry-state callback delivered to boot progress presentation.
pub type EntryStateCallback = Arc<dyn Fn(String, LoaderEntryState) + Send + Sync + 'static>;

/// Plugin view of one boot-manifest row consumed by composition.
#[derive(Clone, Debug, PartialEq)]
pub struct BootPluginRow {
    pub id: String,
    pub inject: Vec<String>,
    pub immediately: bool,
    pub config: Option<Value>,
}

/// Parsed manifest rows as entry composition consumes them.
#[derive(Clone, Debug, PartialEq)]
pub struct BootManifest {
    pub rev: String,
    pub plugins: Vec<BootPluginRow>,
}

/// Structural port implemented by the native Loader/module-system adapter.
///
/// Method names follow the operations `bootClient` performs in the source. Error
/// text is already display text; the shell does not wrap or rewrite it.
#[async_trait(?Send)]
pub trait ClientBootAdapter {
    /// Mount the Loader plugin at the root context.
    async fn install_loader(&mut self) -> Result<(), String>;
    /// Install the module system as the Loader's internal module loader.
    fn install_module_loader(&mut self);
    /// Subscribe the adapter's `internal/status` projection to the boot progress sink.
    fn install_status_projection(&mut self, sink: EntryStateCallback);
    /// Create one Loader entry for each manifest row and start importing their modules.
    async fn start_entries(&mut self, rows: &[BootPluginRow]) -> Result<(), String>;
    /// Names of entries that have no fiber after initial creation/import.
    fn fiberless_entry_names(&self) -> Vec<String>;
    /// Wait for Loader quiescence.
    async fn await_loader(&mut self) -> Result<(), String>;
    /// Structural audit projection of the Loader's entries in iteration order.
    fn entries(&self) -> Vec<LoaderEntryProjection>;
    /// Recorded module-system import error for one fiberless entry.
    fn import_error(&self, name: &str) -> Option<String>;
    /// Whether the root context currently provides a service key.
    fn service_available(&self, name: &str) -> bool;
    /// Emit the optional-entry warning through the host console equivalent.
    fn warn(&mut self, message: &str);
}

/// Project one Cordis `internal/status` event exactly as `bootClient` does:
/// entries without a fiber produce no progress event.
pub fn project_internal_status(
    entry_name: Option<String>,
    fiber_state: Option<super::FiberState>,
) -> Option<(String, LoaderEntryState)> {
    Some((entry_name?, fiber_state?.label()))
}

/// Read a settled failed fiber's recorded activation error through its await face.
///
/// Cordis rethrows the activation error from `fiber.await()`. A fiber that
/// unexpectedly succeeds at this point has no recorded reason, yielding the bare
/// `failed` label exactly as the source audit does.
pub async fn activation_failure<T, E, Fut>(fiber_await: Fut) -> String
where
    Fut: Future<Output = Result<T, E>>,
    E: Display,
{
    match fiber_await.await {
        Err(error) => format!("failed: {error}"),
        Ok(_) => "failed".into(),
    }
}

/// Compose the client plugin tree and audit activation at Loader quiescence.
///
/// The ordering is the externally visible contract: install Loader, install the
/// module system, subscribe status, mark every roster row loading, start entry
/// imports, mark fiberless rows failed, await quiescence, then audit. Optional
/// failures produce exactly one warning; required failures reject with the full
/// fatal report.
pub async fn boot_client<A>(
    adapter: &mut A,
    manifest: &BootManifest,
    on_entry_state: EntryStateCallback,
) -> Result<(), String>
where
    A: ClientBootAdapter + ?Sized,
{
    adapter.install_loader().await?;
    adapter.install_module_loader();
    adapter.install_status_projection(on_entry_state.clone());
    for row in &manifest.plugins {
        on_entry_state(row.id.clone(), LoaderEntryState::Loading);
    }
    adapter.start_entries(&manifest.plugins).await?;
    for name in adapter.fiberless_entry_names() {
        on_entry_state(name, LoaderEntryState::Failed);
    }
    adapter.await_loader().await?;
    let entries = adapter.entries();
    match audit_entries(
        &entries,
        |name| adapter.import_error(name),
        |service| adapter.service_available(service),
    ) {
        EntriesAudit::Active => Ok(()),
        EntriesAudit::Warning { message, .. } => {
            adapter.warn(&message);
            Ok(())
        }
        EntriesAudit::Fatal { message, .. } => Err(message),
    }
}

/// Transport hooks whose per-field explicit seams win over a pre-injected page transport.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransportHooks<L, R> {
    pub load_bundle: Option<L>,
    pub resolve_asset: Option<R>,
}

/// Explicit boot seams accepted by the source application entry.
pub type BootSeams<L, R> = TransportHooks<L, R>;

/// Inputs passed to the Host-installed module-system facade.
#[derive(Clone)]
pub struct ClientModuleCreateOptions<L, R> {
    pub boot: Value,
    pub static_modules: Vec<super::seed::DshClientModuleManifest>,
    pub load_bundle: Option<L>,
    pub resolve_asset: Option<R>,
}

/// Assemble the module-system creation options with the source transport precedence.
pub fn client_module_create_options<L: Clone, R: Clone>(
    boot: Value,
    static_modules: Vec<super::seed::DshClientModuleManifest>,
    injected: &TransportHooks<L, R>,
    seams: &TransportHooks<L, R>,
) -> ClientModuleCreateOptions<L, R> {
    let transport = resolve_transport_hooks(injected, seams);
    ClientModuleCreateOptions {
        boot,
        static_modules,
        load_bundle: transport.load_bundle,
        resolve_asset: transport.resolve_asset,
    }
}

/// Resolve transport precedence field by field: explicit caller seams, then the
/// pre-injected transport, then the module-system default.
pub fn resolve_transport_hooks<L: Clone, R: Clone>(
    injected: &TransportHooks<L, R>,
    seams: &TransportHooks<L, R>,
) -> TransportHooks<L, R> {
    TransportHooks {
        load_bundle: seams
            .load_bundle
            .clone()
            .or_else(|| injected.load_bundle.clone()),
        resolve_asset: seams
            .resolve_asset
            .clone()
            .or_else(|| injected.resolve_asset.clone()),
    }
}

/// Structural environment operations owned outside the boot kernel.
#[async_trait(?Send)]
pub trait AppBootHost {
    /// Wait for the boot-injection owner's readiness deferred; absent owners return immediately.
    async fn wait_boot_ready(&mut self) -> Result<(), String>;
    /// Whether the Host-installed module loader facade exists.
    fn module_loader_available(&self) -> bool;
    /// Create the module system from the boot graph, static modules, transport, and explicit seams.
    async fn create_modules(&mut self) -> Result<(), String>;
    /// Parsed manifest owned by the created module system.
    fn manifest(&self) -> BootManifest;
    /// Start one entry prefetch and return its completion future.
    ///
    /// Implementations must start transport work before returning, matching the
    /// source's eager `modules.prefetch(id)` promises; Rust async bodies alone are
    /// lazy and would invert the shell's set-total/prefetch ordering. Errors are
    /// consumed by the future because the Loader import retries and reports them.
    fn prefetch<'a>(&'a self, id: &'a str) -> Pin<Box<dyn Future<Output = ()> + 'a>>;
    /// Run the Loader composition and activation audit, normally through [`boot_client`].
    async fn compose_client(&mut self, on_entry_state: EntryStateCallback) -> Result<(), String>;
    /// Install the shell's window-drag recollection watcher.
    fn install_drag_recall(&mut self);
    /// Remove a previously installed drag watcher.
    fn uninstall_drag_recall(&mut self);
    /// Mount the native application renderer.
    async fn mount_client(&mut self) -> Result<(), String>;
    /// Console-error equivalent for a boot failure.
    fn console_error(&mut self, reason: &str);
    /// Dispose the client plugin tree.
    async fn dispose_plugins(&mut self) -> Result<(), String>;
    /// Dispose the module system.
    async fn dispose_modules(&mut self) -> Result<(), String>;
}

/// Browser-entry lifecycle with the source shell's exact failure ownership policy.
pub struct AppWebEntry<H> {
    host: H,
    composition: BrowserClientComposition,
    progress: Progress,
    drag_recall_installed: bool,
    page_disposed: bool,
    last_failure: Option<String>,
}

impl<H: AppBootHost> AppWebEntry<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            composition: BrowserClientComposition::new(),
            progress: Progress::default(),
            drag_recall_installed: false,
            page_disposed: false,
            last_failure: None,
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// Static native composition root activated by this boot.
    pub fn composition(&self) -> &BrowserClientComposition {
        &self.composition
    }

    /// Attach validated host boot routing/transport state before `run` activates
    /// the composition. Activation consumes the startup deep link exactly once.
    pub fn attach_boot_app(&mut self, app: BrowserApp) {
        self.composition.attach_boot_app(app);
    }

    pub fn last_failure(&self) -> Option<&str> {
        self.last_failure.as_deref()
    }

    pub fn page_disposed(&self) -> bool {
        self.page_disposed
    }

    /// Run boot to application mount or failure presentation.
    ///
    /// Like the source `run`, this method resolves rather than rejecting. A caller-
    /// supplied failure sink owns fatal presentation and keeps the loading page
    /// unchanged; without one the complete report is put on the boot page.
    pub async fn run(&mut self, mut on_failure: Option<&mut dyn FnMut(String)>) {
        match self.run_inner().await {
            Ok(()) => {}
            Err(reason) => {
                self.host.console_error(&reason);
                if let Some(report) = on_failure.as_deref_mut() {
                    report(reason.clone());
                } else {
                    self.progress.fail(reason.clone());
                }
                self.last_failure = Some(reason);
            }
        }
    }

    async fn run_inner(&mut self) -> Result<(), String> {
        self.host.wait_boot_ready().await?;
        if !self.host.module_loader_available() {
            return Err("web boot: window.__ModuleLoader__ bootstrap facade is missing".into());
        }
        self.host.create_modules().await?;
        let manifest = self.host.manifest();
        let immediate: Vec<_> = manifest
            .plugins
            .iter()
            .filter(|row| row.immediately)
            .map(|row| row.id.clone())
            .collect();
        let prefetching: Vec<_> = immediate.iter().map(|id| self.host.prefetch(id)).collect();
        self.progress.set_total(manifest.plugins.len());
        join_all(prefetching).await;

        let observed = Arc::new(Mutex::new(Vec::<(String, State)>::new()));
        let observed_sink = observed.clone();
        let on_entry_state: EntryStateCallback = Arc::new(move |name, state| {
            // A failed entry may be optional; only the audit decides whether the
            // boot page reports a failure, so raw failed labels never reach it.
            if state == LoaderEntryState::Failed {
                return;
            }
            let state = match state {
                LoaderEntryState::Pending => State::Pending(Vec::new()),
                LoaderEntryState::Loading => State::Loading,
                LoaderEntryState::Active => State::Active,
                LoaderEntryState::Failed => unreachable!(),
                LoaderEntryState::Disposed => State::Disposed,
                LoaderEntryState::Unloading => State::Unloading,
            };
            observed_sink
                .lock()
                .expect("boot state observations poisoned")
                .push((name, state));
        });
        self.host.compose_client(on_entry_state).await?;
        for (name, state) in observed
            .lock()
            .expect("boot state observations poisoned")
            .iter()
        {
            self.progress.update(name.clone(), state.clone());
        }
        // Statically linked native feature modules compose before renderer
        // mount, matching the browser activation-before-mount ordering. Dynamic
        // loader entries above remain the transport/module-loading lane.
        self.composition.activate();
        if let BrowserCompositionStatus::Failed(rows) = &self.composition.status {
            return Err(format!(
                "web boot: static composition failed: {}",
                rows.join("; ")
            ));
        }
        self.host.install_drag_recall();
        self.drag_recall_installed = true;
        self.host.mount_client().await
    }

    /// Dispose the plugin tree, module system, drag watcher, and boot page in the
    /// source's guaranteed order. Every owner is attempted; the first error is returned.
    pub async fn dispose(&mut self) -> Result<(), String> {
        if self.drag_recall_installed {
            self.host.uninstall_drag_recall();
            self.drag_recall_installed = false;
        }
        self.composition.shutdown();
        let plugin_error = self.host.dispose_plugins().await.err();
        let modules_error = self.host.dispose_modules().await.err();
        self.page_disposed = true;
        // JavaScript `finally` propagation gives the module-system disposal error
        // precedence when both nested teardown operations fail.
        match modules_error.or(plugin_error) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u143c::{FiberProjection, FiberState};
    use std::collections::VecDeque;

    #[derive(Default)]
    struct AdapterProbe {
        calls: Vec<String>,
        entries: Vec<LoaderEntryProjection>,
        services: Vec<String>,
        warnings: Vec<String>,
    }

    #[async_trait(?Send)]
    impl ClientBootAdapter for AdapterProbe {
        async fn install_loader(&mut self) -> Result<(), String> {
            self.calls.push("install-loader".into());
            Ok(())
        }
        fn install_module_loader(&mut self) {
            self.calls.push("install-modules".into());
        }
        fn install_status_projection(&mut self, _sink: EntryStateCallback) {
            self.calls.push("install-status".into());
        }
        async fn start_entries(&mut self, rows: &[BootPluginRow]) -> Result<(), String> {
            self.calls.push(format!("start:{}", rows.len()));
            Ok(())
        }
        fn fiberless_entry_names(&self) -> Vec<String> {
            self.entries
                .iter()
                .filter(|entry| entry.fiber.is_none())
                .map(|entry| entry.name.clone())
                .collect()
        }
        async fn await_loader(&mut self) -> Result<(), String> {
            self.calls.push("await".into());
            Ok(())
        }
        fn entries(&self) -> Vec<LoaderEntryProjection> {
            self.entries.clone()
        }
        fn import_error(&self, _name: &str) -> Option<String> {
            None
        }
        fn service_available(&self, name: &str) -> bool {
            self.services.iter().any(|service| service == name)
        }
        fn warn(&mut self, message: &str) {
            self.warnings.push(message.to_owned());
        }
    }

    fn manifest(ids: &[&str]) -> BootManifest {
        BootManifest {
            rev: "graph".into(),
            plugins: ids
                .iter()
                .map(|id| BootPluginRow {
                    id: (*id).to_owned(),
                    inject: Vec::new(),
                    immediately: false,
                    config: None,
                })
                .collect(),
        }
    }

    #[test]
    fn boot_client_marks_loading_then_fiberless_failed_and_audits_after_quiescence() {
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut adapter = AdapterProbe {
                entries: vec![
                    LoaderEntryProjection::fiberless("ghost"),
                    LoaderEntryProjection::with_fiber(
                        "active",
                        FiberProjection::new(LoaderEntryState::Active),
                    ),
                ],
                ..AdapterProbe::default()
            };
            let events = Arc::new(Mutex::new(Vec::new()));
            let event_sink = events.clone();
            boot_client(
                &mut adapter,
                &manifest(&["ghost", "active"]),
                Arc::new(move |name, state| {
                    event_sink
                        .lock()
                        .unwrap()
                        .push(format!("{}:{}", name, state.as_str()));
                }),
            )
            .await
            .unwrap();
            assert_eq!(
                adapter.calls,
                ["install-loader", "install-modules", "install-status", "start:2", "await"]
            );
            assert_eq!(
                events.lock().unwrap().as_slice(),
                ["ghost:loading", "active:loading", "ghost:failed"]
            );
            assert_eq!(
                adapter.warnings,
                [
                    "web boot: warning: 1 entry did not activate\nghost: import failed (see console for the import error)"
                ]
            );
        });
    }

    #[test]
    fn activation_failure_reads_the_settled_fiber_error() {
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            assert_eq!(
                activation_failure(std::future::ready(Err::<(), _>("Error: apply boom"))).await,
                "failed: Error: apply boom"
            );
            assert_eq!(
                activation_failure(std::future::ready(Ok::<(), String>(()))).await,
                "failed"
            );
        });
    }

    #[test]
    fn internal_status_projection_drops_entries_without_fibers() {
        assert_eq!(
            project_internal_status(Some("row".into()), Some(FiberState::Active)),
            Some(("row".into(), LoaderEntryState::Active))
        );
        assert_eq!(project_internal_status(Some("row".into()), None), None);
        assert_eq!(
            project_internal_status(None, Some(FiberState::Active)),
            None
        );
    }

    #[test]
    fn explicit_transport_fields_win_individually() {
        let injected = TransportHooks {
            load_bundle: Some("injected-load"),
            resolve_asset: Some("injected-asset"),
        };
        let seams = TransportHooks {
            load_bundle: Some("seam-load"),
            resolve_asset: None,
        };
        assert_eq!(
            resolve_transport_hooks(&injected, &seams),
            TransportHooks {
                load_bundle: Some("seam-load"),
                resolve_asset: Some("injected-asset"),
            }
        );
    }

    struct HostProbe {
        events: Vec<String>,
        manifest: BootManifest,
        ready_error: Option<String>,
        compose_error: Option<String>,
        facade: bool,
        pending_prefetch: Arc<Mutex<VecDeque<String>>>,
    }

    impl HostProbe {
        fn new(ids: &[(&str, bool)]) -> Self {
            Self {
                events: Vec::new(),
                manifest: BootManifest {
                    rev: "graph".into(),
                    plugins: ids
                        .iter()
                        .map(|(id, immediately)| BootPluginRow {
                            id: (*id).to_owned(),
                            inject: Vec::new(),
                            immediately: *immediately,
                            config: None,
                        })
                        .collect(),
                },
                ready_error: None,
                compose_error: None,
                facade: true,
                pending_prefetch: Arc::new(Mutex::new(VecDeque::new())),
            }
        }
    }

    #[async_trait(?Send)]
    impl AppBootHost for HostProbe {
        async fn wait_boot_ready(&mut self) -> Result<(), String> {
            self.events.push("ready".into());
            match self.ready_error.clone() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }
        fn module_loader_available(&self) -> bool {
            self.facade
        }
        async fn create_modules(&mut self) -> Result<(), String> {
            self.events.push("create-modules".into());
            Ok(())
        }
        fn manifest(&self) -> BootManifest {
            self.manifest.clone()
        }
        fn prefetch<'a>(&'a self, id: &'a str) -> Pin<Box<dyn Future<Output = ()> + 'a>> {
            self.pending_prefetch.lock().unwrap().push_back(id.into());
            Box::pin(async {})
        }
        async fn compose_client(
            &mut self,
            on_entry_state: EntryStateCallback,
        ) -> Result<(), String> {
            self.events.push("compose".into());
            for row in self.manifest.plugins.clone() {
                on_entry_state(row.id, LoaderEntryState::Active);
            }
            match self.compose_error.clone() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }
        fn install_drag_recall(&mut self) {
            self.events.push("drag-install".into());
        }
        fn uninstall_drag_recall(&mut self) {
            self.events.push("drag-remove".into());
        }
        async fn mount_client(&mut self) -> Result<(), String> {
            self.events.push("mount".into());
            Ok(())
        }
        fn console_error(&mut self, reason: &str) {
            self.events.push(format!("error:{reason}"));
        }
        async fn dispose_plugins(&mut self) -> Result<(), String> {
            self.events.push("dispose-plugins".into());
            Ok(())
        }
        async fn dispose_modules(&mut self) -> Result<(), String> {
            self.events.push("dispose-modules".into());
            Ok(())
        }
    }

    #[test]
    fn app_entry_orders_boot_and_ignores_prefetch_errors() {
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let host = HostProbe::new(&[("immediate", true), ("normal", false)]);
            let prefetch = host.pending_prefetch.clone();
            let mut entry = AppWebEntry::new(host);
            entry.run(None).await;
            assert_eq!(
                entry.host().events,
                [
                    "ready",
                    "create-modules",
                    "compose",
                    "drag-install",
                    "mount"
                ]
            );
            assert_eq!(
                prefetch.lock().unwrap().iter().cloned().collect::<Vec<_>>(),
                ["immediate"]
            );
            assert_eq!(entry.progress().arc_degrees(), 288);
            assert!(entry.last_failure().is_none());
            entry.dispose().await.unwrap();
            assert_eq!(
                entry.host().events,
                [
                    "ready",
                    "create-modules",
                    "compose",
                    "drag-install",
                    "mount",
                    "drag-remove",
                    "dispose-plugins",
                    "dispose-modules"
                ]
            );
            assert!(entry.page_disposed());
        });
    }

    #[test]
    fn missing_facade_uses_the_exact_error_and_carrier_presentation_keeps_loading() {
        let runtime = dsh_ui_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let host = HostProbe {
                facade: false,
                ..HostProbe::new(&[])
            };
            let mut entry = AppWebEntry::new(host);
            let mut failures = Vec::new();
            let mut callback = |reason: String| failures.push(reason);
            entry.run(Some(&mut callback)).await;
            let missing = "web boot: window.__ModuleLoader__ bootstrap facade is missing";
            assert_eq!(failures, [missing]);
            assert_eq!(
                entry.host().events,
                vec!["ready".to_owned(), format!("error:{missing}")]
            );
            assert!(entry.progress().failure().is_none());
        });
    }
}
