//! Native desktop launch lifecycle: single-instance ownership, activation
//! routing, the supervised Host child, and graceful quit.
//!
//! Oracle: `apps/desktop/src/main.ts` (`open-url`, `activate`, `before-quit`)
//! and `apps/desktop/src/backend-controller.ts`. The shell reaches the Host
//! only through its external loopback protocol.

pub use dsh_host::supervisor::BackendState;
use dsh_host::{
    desktop_runtime,
    instance::{self, Activation, Claim},
    supervisor::{BackendController, HostLaunch, ProcessBackend},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

/// Upper bound on shell-side Host teardown after the user approved quitting:
/// the controller's own 10 s graceful + 5 s SIGTERM + 5 s SIGKILL ladder.
const QUIT_DEADLINE: Duration = Duration::from_secs(21);

pub enum Startup {
    Owner(Launch),
    /// A running owner was asked to focus; this process must exit.
    Forwarded,
}

pub struct Launch {
    runtime: tokio::runtime::Runtime,
    backend: Option<Arc<BackendController<ProcessBackend>>>,
    activations: mpsc::UnboundedSender<Activation>,
    pending: Option<mpsc::UnboundedReceiver<Activation>>,
    backend_states: Option<mpsc::UnboundedReceiver<BackendState>>,
    quitting: Arc<AtomicBool>,
}

impl Launch {
    /// Claim ownership before any profile state is touched.
    pub fn claim() -> Startup {
        let (activations, pending) = mpsc::unbounded_channel();
        #[cfg(unix)]
        match instance::claim(&instance_directory(), &Activation::Focus) {
            Ok(Claim::Forwarded) => return Startup::Forwarded,
            Ok(Claim::Primary(owner)) => {
                let activations = activations.clone();
                owner.accept(move |activation| {
                    let _ = activations.send(activation);
                });
            }
            Err(error) => {
                tracing_error(&format!("single-instance ownership unavailable: {error}"));
            }
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("dsh-launch")
            .enable_all()
            .build()
            .expect("desktop launch runtime");
        let (states, backend_states) = mpsc::unbounded_channel();
        let backend = host_launch(&instance_directory()).map(|launch| {
            BackendController::new(
                move |generation, on_failure| {
                    ProcessBackend::new(launch.clone(), generation, on_failure)
                },
                move |state: &BackendState| {
                    let _ = states.send(state.clone());
                },
            )
        });
        Startup::Owner(Self {
            runtime,
            backend,
            activations,
            pending: Some(pending),
            backend_states: Some(backend_states),
            quitting: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Start the first backend generation.
    pub fn start_backend(&self) {
        if let Some(backend) = self.backend.clone() {
            self.runtime.spawn(async move {
                let _ = backend.start(async { Ok(()) }).await;
            });
        }
    }

    /// Route a platform URL; only `dsh://open` focuses the owner.
    pub fn open_urls(&self, urls: Vec<String>) {
        for activation in urls.iter().filter_map(|url| instance::deep_link(url)) {
            let _ = self.activations.send(activation);
        }
    }

    pub fn activations(&mut self) -> Option<mpsc::UnboundedReceiver<Activation>> {
        self.pending.take()
    }

    pub fn backend_states(&mut self) -> Option<mpsc::UnboundedReceiver<BackendState>> {
        self.backend_states.take()
    }

    pub fn backend(&self) -> Option<Arc<BackendController<ProcessBackend>>> {
        self.backend.clone()
    }

    /// Host-capable runtime used by verified native services whose public APIs
    /// are async tokio operations (notably open-in-app resolution/launching).
    pub fn runtime_handle(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    /// Begin quitting once; resolves after the Host child has stopped or the
    /// deadline expired. Later calls resolve immediately.
    pub fn quit(&self) -> impl Future<Output = ()> + Send + 'static {
        let first = !self.quitting.swap(true, Ordering::SeqCst);
        let backend = self.backend.clone().filter(|_| first);
        let teardown = self.runtime.spawn(async move {
            if let Some(backend) = backend {
                match tokio::time::timeout(QUIT_DEADLINE, backend.close()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => tracing_error(&format!("desktop backend close: {error}")),
                    Err(_) => tracing_error("desktop backend close timed out"),
                }
            }
        });
        async move {
            let _ = teardown.await;
        }
    }
}

/// `DSH_DESKTOP_HOST` names the Host executable; otherwise a sibling `dsh`
/// binary is used. Without either the shell runs without a backend.
fn host_launch(instance_dir: &std::path::Path) -> Option<HostLaunch> {
    let program = std::env::var_os("DSH_DESKTOP_HOST")
        .map(PathBuf::from)
        .or_else(|| {
            let sibling = std::env::current_exe().ok()?.with_file_name("dsh");
            sibling.is_file().then_some(sibling)
        })?;
    let layout = desktop_runtime::layout(instance_dir);
    if let Err(error) = desktop_runtime::ensure_project_profile(&layout.project_dir) {
        tracing_error(&format!(
            "desktop project profile initialization failed at {}: {error}",
            layout.project_dir.display()
        ));
        return None;
    }
    let primary_runtime = std::env::var_os("DSH_PRIMARY_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| layout.runtime_dir.join("runtime/primary-runtime"));
    Some(HostLaunch {
        program,
        args: vec![
            "desktop-host".into(),
            layout.runtime_dir.clone().into_os_string(),
            layout.project_dir.clone().into_os_string(),
        ],
        env: vec![
            ("DSH_DESKTOP_RUNTIME_DIR".into(), layout.runtime_dir.into()),
            (
                "DSH_DESKTOP_PROJECT_DIR".into(),
                layout.project_dir.clone().into(),
            ),
            ("DSH_PRIMARY_RUNTIME".into(), primary_runtime.into()),
        ],
        cwd: Some(layout.project_dir),
    })
}

/// Profile-scoped ownership directory, overridable for isolated profiles.
pub(crate) fn instance_directory() -> PathBuf {
    if let Some(directory) = std::env::var_os("DSH_DESKTOP_INSTANCE_DIR") {
        return directory.into();
    }
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/dsh-gpui")
    } else if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
        PathBuf::from(state).join("dsh-gpui")
    } else {
        home.join(".local/state/dsh-gpui")
    }
}

fn tracing_error(message: &str) {
    eprintln!("dsh-gpui: {message}");
}
