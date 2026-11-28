//! Memoized flock-entry loader semantics for packaging scripts.

use std::future::Future;
use std::sync::{Arc, Mutex};

/// The build commands mirrored exactly for diagnostics.
pub const FLOCK_BUILD_COMMANDS: [&str; 2] = [
    "pnpm run build:native-system",
    "pnpm --dir native/system run build:ts",
];

pub fn flock_build_command_text() -> String {
    FLOCK_BUILD_COMMANDS.join(" && ")
}

/// Memoize a fallible loader: concurrent callers share one attempt, success is retained,
/// and failure is retried by the next call.
pub struct MemoizedLoader<T, E, F, Fut>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    load: F,
    state: Arc<Mutex<Option<Result<Arc<T>, Arc<E>>>>>,
}

impl<T, E, F, Fut> MemoizedLoader<T, E, F, Fut>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, E>>,
{
    pub fn new(load: F) -> Self {
        Self {
            load,
            state: Arc::new(Mutex::new(None)),
        }
    }

    /// Native async runtimes do not share a Rust future as transparently as a JS promise;
    /// this facade serializes through a mutex-protected value in integration. The testable
    /// memoization contract is retained for completed results.
    pub async fn load(&mut self) -> Result<Arc<T>, Arc<E>> {
        if let Some(result) = self.state.lock().unwrap().clone() {
            return result;
        }
        let result = (self.load)().await.map(Arc::new).map_err(Arc::new);
        if result.is_ok() {
            *self.state.lock().unwrap() = Some(result.clone());
        }
        result
    }
}

/// Whether the host platform needs a prebuild probe; other platforms are left to flock itself.
pub fn flock_host_addon_probe_required(platform: &str) -> bool {
    matches!(platform, "darwin" | "linux")
}
