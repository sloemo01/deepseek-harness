//! Serialized profile and module reloads.

pub mod error;
pub mod manifest;
mod modules;
mod watch;

use dsh_boot_cmdline::units::u100a::AppReady;
use dsh_cordis::{Context, Plugin};
use dsh_prelude::{
    anyhow::{Result, anyhow},
    async_trait,
    tokio::{
        self,
        sync::{Mutex, watch as signal},
        task::JoinHandle,
    },
    tracing,
};
pub use modules::{LoadedModule, ModuleGraph, PendingModule, PendingReason, Replacement};
use std::{
    collections::BTreeSet,
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as PathLock},
    time::Duration,
};

pub const HMR_SERVICE: &str = "hmr";

tokio::task_local! {
    static TRANSACTION: usize;
}

#[derive(Debug, thiserror::Error)]
pub enum TransactionError {
    #[error("HMR transactions cannot be nested")]
    Nested,
    #[error("HMR is disposed")]
    Disposed,
    #[error("HMR profile reconciliation must run inside run_exclusive")]
    OutsideTransaction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartReason {
    ModuleComparison,
    PackageMoved,
}

impl std::fmt::Display for RestartReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ModuleComparison => "module-comparison",
            Self::PackageMoved => "package-moved",
        })
    }
}

#[derive(Debug, Default)]
pub struct Reconciliation {
    pub warnings: Vec<String>,
    pub pending: Vec<PendingModule>,
    pub restart_reason: Option<RestartReason>,
}

/// Profile owner and legacy module bridge. Each call is awaited inside the
/// coordinator's transaction before another reload can begin.
#[async_trait]
pub trait Runtime: Send + Sync {
    /// Return the graph of loaded modules. Return None when cache inspection is unavailable.
    async fn loaded_modules(&self) -> Result<Option<ModuleGraph>>;
    async fn invalidate_manifest(&self, path: &Path) -> Result<()>;
    /// Stop and evict the specified generation, then recompose from current profile inputs.
    /// Restart its managed entries, retry failed imports and check all required entries.
    async fn reconcile(
        &self,
        required: &[String],
        replacement: &Replacement,
    ) -> Result<Reconciliation>;
    /// Refresh an Include tree or publish a change event for an unclaimed file.
    async fn refresh_path(&self, path: &Path) -> Result<()>;
    /// Replace watched modules using the supplied reload plan and emit completed replacements.
    async fn reload_modules(&self, replacement: &Replacement) -> Result<()>;
    async fn request_restart(&self) -> Result<()>;
}

pub struct Hmr {
    gate: Mutex<()>,
    closed: signal::Sender<bool>,
    runtime: Arc<dyn Runtime>,
    identities: Mutex<modules::Identities>,
    watch_paths: PathLock<BTreeSet<PathBuf>>,
}

impl Hmr {
    fn transaction_id(&self) -> usize {
        std::ptr::from_ref(self).addr()
    }

    pub fn new(runtime: Arc<dyn Runtime>) -> Self {
        Self {
            gate: Mutex::new(()),
            closed: signal::Sender::new(false),
            runtime,
            identities: Mutex::new(modules::Identities::default()),
            watch_paths: PathLock::default(),
        }
    }

    pub async fn run_exclusive<T>(&self, operation: impl Future<Output = Result<T>>) -> Result<T> {
        self.check_transaction_entry()?;
        let _transaction = self.gate.lock().await;
        if *self.closed.borrow() {
            return Err(TransactionError::Disposed.into());
        }
        TRANSACTION.scope(self.transaction_id(), operation).await
    }

    /// Validate the caller's context before spawning work that will enter this coordinator.
    pub fn check_transaction_entry(&self) -> Result<(), TransactionError> {
        if TRANSACTION.try_with(|_| ()).is_ok() {
            Err(TransactionError::Nested)
        } else if *self.closed.borrow() {
            Err(TransactionError::Disposed)
        } else {
            Ok(())
        }
    }

    /// Watch loaded modules and profile inputs after the process readiness barrier.
    pub async fn watch(
        self: &Arc<Self>,
        config: WatchConfig,
        ready: Option<Arc<AppReady>>,
    ) -> Result<Watcher> {
        let input = tokio::task::spawn_blocking(move || watch::Inputs::new(config)).await??;
        tracing::info!(
            roots = ?input.config().roots,
            base = %input.config().base.display(),
            "watching module roots"
        );
        let registration = self.register_paths(input.exact().clone())?;
        Ok(self.spawn_watcher(move |service, closed, stop| async move {
            let _registration = registration;
            watch::run(input, service, ready, closed, stop).await;
        }))
    }

    /// Watch a single configuration file, including creation and deletion.
    pub async fn watch_config<F, Fut>(
        self: &Arc<Self>,
        path: PathBuf,
        interval: Duration,
        refresh: F,
    ) -> Result<Watcher>
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        dsh_prelude::anyhow::ensure!(!interval.is_zero(), "HMR watch interval must be positive");
        dsh_prelude::anyhow::ensure!(
            path.is_absolute(),
            "HMR configuration file path must be absolute"
        );
        let path = tokio::task::spawn_blocking(move || watch::canonical_missing(&path)).await??;
        let registration = self.register_paths(BTreeSet::from([path.clone()]))?;
        Ok(self.spawn_watcher(move |service, closed, stop| async move {
            let _registration = registration;
            watch::run_exact(path, interval, refresh, service, closed, stop).await;
        }))
    }

    fn register_paths(self: &Arc<Self>, paths: BTreeSet<PathBuf>) -> Result<RegisteredPaths> {
        let mut registered = self.watch_paths.lock().expect("configuration paths");
        if *self.closed.borrow() {
            return Err(TransactionError::Disposed.into());
        }
        if let Some(duplicate) = paths.intersection(&registered).next() {
            return Err(anyhow!(
                "config path already registered: {}",
                duplicate.display()
            ));
        }
        registered.extend(paths.iter().cloned());
        Ok(RegisteredPaths {
            service: self.clone(),
            paths,
        })
    }

    fn spawn_watcher<F, Fut>(self: &Arc<Self>, run: F) -> Watcher
    where
        F: FnOnce(Arc<Self>, signal::Receiver<bool>, signal::Receiver<bool>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let stop = signal::Sender::new(false);
        let task = tokio::spawn(run(self.clone(), self.closed.subscribe(), stop.subscribe()));
        Watcher {
            stop,
            task: Some(task),
            owner: self.transaction_id(),
        }
    }

    /// Recompose a profile with the same serialization used by automatic file reloads.
    pub async fn reconcile_profile(&self, required: &[String]) -> Result<Reconciliation> {
        self.run_exclusive(self.reconcile_current(required)).await
    }

    pub async fn reconcile_in_transaction(&self, required: &[String]) -> Result<Reconciliation> {
        if TRANSACTION.try_with(|id| *id) != Ok(self.transaction_id()) {
            return Err(TransactionError::OutsideTransaction.into());
        }
        self.reconcile_current(required).await
    }

    async fn reconcile_current(&self, required: &[String]) -> Result<Reconciliation> {
        let graph = match self.runtime.loaded_modules().await {
            Ok(graph) => graph,
            Err(error) => {
                tracing::warn!(%error, "comparing loaded modules with disk failed");
                None
            }
        };
        let comparison = if let Some(graph) = &graph {
            Some(self.identities.lock().await.compare(graph))
        } else {
            None
        };
        let mut replacement = match (&graph, &comparison) {
            (Some(graph), Some(comparison)) => graph.plan(&comparison.stale),
            _ => Replacement::default(),
        };
        if let Some(graph) = &graph {
            replacement.failed.extend(
                graph
                    .modules
                    .iter()
                    .filter(|module| module.failed && module.profile_owned && !module.host_owned)
                    .map(|module| module.file.clone()),
            );
        }
        for manifest in &replacement.manifests {
            self.runtime.invalidate_manifest(manifest).await?;
        }
        let mut result = self.runtime.reconcile(required, &replacement).await?;
        if graph.is_none() {
            result
                .restart_reason
                .get_or_insert(RestartReason::ModuleComparison);
        }
        result.pending.extend(replacement.pending);
        if let Some(compared) = comparison {
            match self.runtime.loaded_modules().await {
                Ok(Some(current)) => {
                    self.identities
                        .lock()
                        .await
                        .record(&current, compared, &result.pending)
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "recording loaded module files failed"),
            }
        }
        Ok(result)
    }

    async fn observe_startup(&self) -> Result<()> {
        if let Some(graph) = self.runtime.loaded_modules().await? {
            self.identities.lock().await.observe(&graph);
        }
        Ok(())
    }

    async fn reload_paths(&self, paths: Vec<PathBuf>) -> Result<()> {
        let graph = self.runtime.loaded_modules().await?;
        let mut changed = Vec::new();
        let mut unclaimed = Vec::new();
        for path in paths {
            if self
                .watch_paths
                .lock()
                .expect("configuration paths")
                .contains(&path)
            {
                continue;
            }
            let is_manifest = path.file_name().is_some_and(|name| name == "package.json")
                && !path
                    .components()
                    .any(|part| part.as_os_str() == "node_modules");
            if is_manifest {
                self.runtime.invalidate_manifest(&path).await?;
            }
            if graph
                .as_ref()
                .is_some_and(|graph| graph.modules.iter().any(|module| module.file == path))
            {
                changed.push(path);
            } else if !is_manifest {
                unclaimed.push(path);
            }
        }
        if let Some(graph) = graph {
            let plan = graph.plan(&changed);
            if plan
                .pending
                .iter()
                .any(|item| item.reason == PendingReason::HostModule)
            {
                return self.runtime.request_restart().await;
            }
            for item in &plan.pending {
                tracing::warn!(file = %item.file.display(), "changed module requires a restart");
            }
            for path in unclaimed {
                if let Err(error) = self.runtime.refresh_path(&path).await {
                    tracing::warn!(file = %path.display(), %error, "refreshing watched path failed");
                }
            }
            if !plan.modules.is_empty() {
                self.runtime.reload_modules(&plan).await?;
                self.identities.lock().await.refresh(&plan.modules);
            }
        } else {
            for path in unclaimed {
                self.runtime.refresh_path(&path).await?;
            }
        }
        Ok(())
    }

    pub async fn close(&self) {
        self.closed.send_replace(true);
        if TRANSACTION.try_with(|id| *id) != Ok(self.transaction_id()) {
            let _transaction = self.gate.lock().await;
        }
    }
}

struct RegisteredPaths {
    service: Arc<Hmr>,
    paths: BTreeSet<PathBuf>,
}

impl Drop for RegisteredPaths {
    fn drop(&mut self) {
        let mut registered = self
            .service
            .watch_paths
            .lock()
            .expect("configuration paths");
        for path in &self.paths {
            registered.remove(path);
        }
    }
}

#[derive(Clone)]
pub struct WatchConfig {
    pub base: PathBuf,
    pub roots: Vec<PathBuf>,
    pub ignored: Vec<String>,
    pub debounce: Duration,
    pub interval: Duration,
    pub profile: Option<ProfileFiles>,
}

#[derive(Clone)]
pub struct ProfileFiles {
    pub manifest: PathBuf,
    pub patches: Vec<PathBuf>,
    pub started_bundles: Vec<String>,
}

#[must_use]
pub struct Watcher {
    stop: signal::Sender<bool>,
    task: Option<JoinHandle<()>>,
    owner: usize,
}

impl Watcher {
    pub async fn close(mut self) {
        self.stop.send_replace(true);
        if TRANSACTION.try_with(|id| *id) != Ok(self.owner) {
            if let Some(task) = self.task.take() {
                let _ = task.await;
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.send_replace(true);
    }
}

pub struct HmrPlugin {
    pub runtime: Arc<dyn Runtime>,
    pub config: WatchConfig,
}

#[async_trait]
impl Plugin for HmrPlugin {
    fn name(&self) -> &'static str {
        "hmr"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let ready = ctx.get::<AppReady>("appReady");
        if self.config.profile.is_some() && ready.is_none() {
            return Err(anyhow!("Profile HMR requires application readiness"));
        }
        let service = Arc::new(Hmr::new(self.runtime.clone()));
        ctx.provide(HMR_SERVICE, service.clone())?;
        let watcher = service.watch(self.config.clone(), ready).await?;
        ctx.effect(move || async move {
            service.close().await;
            watcher.close().await;
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_boot_cmdline::units::u100a::{AppExit, Launcher};
    use std::{fs, io};
    use tokio::sync::mpsc;

    struct LiveRuntime(mpsc::UnboundedSender<Vec<String>>);

    #[async_trait]
    impl Runtime for LiveRuntime {
        async fn loaded_modules(&self) -> Result<Option<ModuleGraph>> {
            Ok(Some(ModuleGraph::default()))
        }
        async fn invalidate_manifest(&self, _: &Path) -> Result<()> {
            Ok(())
        }
        async fn reconcile(&self, required: &[String], _: &Replacement) -> Result<Reconciliation> {
            self.0
                .send(required.to_vec())
                .map_err(|_| io::Error::other("observer gone"))?;
            Ok(Reconciliation::default())
        }
        async fn refresh_path(&self, _: &Path) -> Result<()> {
            Ok(())
        }
        async fn reload_modules(&self, _: &Replacement) -> Result<()> {
            Ok(())
        }
        async fn request_restart(&self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn profile_watcher_observes_missing_parents_and_unmounts_with_the_runtime() {
        let directory = tempfile::tempdir().unwrap();
        let ready = Arc::new(AppReady::default());
        let launcher = Launcher {
            ready: Some(ready.clone()),
            args: Vec::new(),
            exit: Arc::new(AppExit(Arc::new(|_| {}))),
        };
        let mut tree = dsh_cordis::Runtime::new();
        tree.mount(&launcher).await.unwrap();
        let (tx, mut observed) = mpsc::unbounded_channel();
        let overlay = directory.path().join("outside/cordis.patch.yml");
        tree.mount(&HmrPlugin {
            runtime: Arc::new(LiveRuntime(tx)),
            config: WatchConfig {
                base: directory.path().to_owned(),
                roots: Vec::new(),
                ignored: Vec::new(),
                debounce: Duration::ZERO,
                interval: Duration::from_millis(10),
                profile: Some(ProfileFiles {
                    manifest: directory.path().join("package.json"),
                    patches: vec![overlay.clone(), overlay.clone()],
                    started_bundles: Vec::new(),
                }),
            },
        })
        .await
        .unwrap();
        fs::create_dir_all(overlay.parent().unwrap()).unwrap();
        fs::write(overlay, "[]").unwrap();
        assert!(observed.try_recv().is_err());
        ready.settle(true);
        let changes = tokio::time::timeout(Duration::from_secs(5), observed.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(changes.is_empty());
        let hmr = tree.get::<Hmr>(HMR_SERVICE).unwrap();
        let required = ["provider".to_owned()];
        hmr.run_exclusive(async {
            let nested = hmr.reconcile_profile(&required).await.unwrap_err();
            assert!(matches!(
                nested.downcast_ref::<TransactionError>(),
                Some(TransactionError::Nested)
            ));
            hmr.reconcile_in_transaction(&required).await
        })
        .await
        .unwrap();
        assert_eq!(observed.recv().await.unwrap(), required);
        tree.shutdown().await;
        let result = hmr.reconcile_profile(&required).await.unwrap_err();
        assert!(matches!(
            result.downcast_ref::<TransactionError>(),
            Some(TransactionError::Disposed)
        ));
    }
}
