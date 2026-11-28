//! Worker assembly entry: image mounting, manifest validation, profile
//! preparation, and the boot orchestration seams.
//!
//! The TypeScript oracle boots the harness JavaScript tree inside one dedicated
//! Web Worker. In the native rewrite, Cordis/app-boot, tunnel transport, and
//! JavaScript evaluation are independent lanes. They are represented here by
//! small explicit traits; this module owns the exact image/layout validation,
//! overlay ordering, manifest errors, environment defaults, profile assembly,
//! and boot-payload shape.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::units::u052a::image_layout::{
    DEFAULT_ROOT, IMAGE_EMPTY_DIRECTORIES, IMAGE_HOME_DIRECTORY, IMAGE_MANIFEST_PATH,
};
use crate::units::u052a::image_manifest::{ImageManifest, parse_image_manifest};
use crate::units::u052a::posix_path::join;
use crate::units::u052b::image_gzip::inflate_image;
use crate::units::u052b::memory_vfs::MemoryVfs;
use crate::units::u052b::tar::parse_tar;
use crate::units::u060a::module_loader::{
    ModuleEvaluator, StaticModuleFactory, WorkerModuleLoader, set_active_module_loader,
};

/// Port reported to the tree when the caller names none; the bind is fake either way.
pub const DEFAULT_PORT: u16 = 3080;
pub const BIN_NAME: &str = "dsh";

/// Image bytes arrive either directly or through a host fetch facade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    Bytes(Vec<u8>),
    Url(String),
}

/// Response facts the oracle reads from `fetch`. `body: None` models a null
/// body; transport failure remains the fetch facade's own error and is not
/// wrapped, matching the oracle's unconstrained rejection.
pub struct ImageResponse {
    pub status: u16,
    pub body: Option<Vec<u8>>,
}

/// Narrow IO seam replacing browser `fetch`. Native streaming adapters may
/// fill `body` incrementally before returning it; decompression and the exact
/// status/null-body errors remain here.
pub trait ImageFetcher {
    fn fetch(&self, url: &str) -> Result<ImageResponse, String>;
}

/// Read and inflate one image. URL fetching is integration-owned because the
/// native runtime has no browser `Response.body` stream.
pub fn read_image(
    image: &ImageSource,
    fetcher: Option<&dyn ImageFetcher>,
) -> Result<Vec<u8>, String> {
    match image {
        ImageSource::Bytes(bytes) => {
            inflate_image(bytes, "the image bytes given to createWorkerHost")
                .map_err(|error| error.to_string())
        }
        ImageSource::Url(url) => {
            let Some(fetcher) = fetcher else {
                return Err(format!(
                    "webworker host: no image fetch implementation is installed for {url}"
                ));
            };
            let response = fetcher.fetch(url)?;
            if !(200..300).contains(&response.status) {
                return Err(format!(
                    "webworker host: image fetch failed with {} for {url}",
                    response.status
                ));
            }
            let Some(bytes) = response.body else {
                return Err(format!(
                    "webworker host: image response for {url} carried no body"
                ));
            };
            inflate_image(&bytes, url).map_err(|error| error.to_string())
        }
    }
}

fn strip_tar_prefix(name: &str) -> &str {
    name.strip_prefix("./").unwrap_or(name)
}

/// Mount a tar image produced by the build-time collector. Entry names must be
/// relative to `root`; file contents are copied because the native VFS owns its
/// bytes.
pub fn load_vfs_image_in_place(
    image: &[u8],
    root: &str,
    vfs: &mut MemoryVfs,
) -> Result<(), String> {
    vfs.seed_directory(root);
    // Entries apply as the archive walks them. The oracle intentionally has no
    // rollback for a malformed later entry, so validation is interleaved with
    // seeding rather than made atomic.
    for entry in parse_tar(image)? {
        let relative_name = strip_tar_prefix(&entry.name);
        if relative_name.starts_with('/') {
            return Err(format!(
                "webworker vfs: image entry must be relative to {root}, received \"{}\"",
                entry.name
            ));
        }
        let target = join(&[root, relative_name]);
        if entry.directory {
            vfs.seed_directory(&target);
        } else {
            vfs.seed(&target, entry.bytes);
            let _ = vfs.chmod(&target, entry.mode & 0o777);
        }
    }
    Ok(())
}

/// Owning convenience matching the oracle's optional-VFS construction form.
/// Integrators that need failure-time visibility use [`load_vfs_image_in_place`].
pub fn load_vfs_image(image: &[u8], root: &str, mut vfs: MemoryVfs) -> Result<MemoryVfs, String> {
    load_vfs_image_in_place(image, root, &mut vfs)?;
    Ok(vfs)
}

/// Apply one ordered data overlay. Only the layout's data directories may be
/// shadowed; traversal and absolute entries fail before normalization.
pub fn load_vfs_overlay(image: &[u8], root: &str, vfs: &mut MemoryVfs) -> Result<(), String> {
    // Same streaming application rule as the base image: earlier entries stay
    // applied when a later entry is invalid.
    for entry in parse_tar(image)? {
        let relative_name = strip_tar_prefix(&entry.name);
        let path = relative_name.strip_suffix('/').unwrap_or(relative_name);
        let segments: Vec<&str> = path.split('/').collect();
        if path.is_empty()
            || relative_name.starts_with('/')
            || segments
                .iter()
                .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
            || !["home", "workspace"].contains(&segments.first().copied().unwrap_or(""))
        {
            return Err(format!(
                "webworker vfs: overlay entry must stay under home/ or workspace, received \"{}\"",
                entry.name
            ));
        }
        let target = join(&[root, path]);
        if entry.directory {
            vfs.seed_directory(&target);
            continue;
        }
        if vfs.exists(&target) && vfs.stat(&target).is_ok_and(|stats| stats.is_directory()) {
            return Err(format!(
                "webworker vfs: overlay file cannot replace directory \"{target}\""
            ));
        }
        vfs.seed(&target, entry.bytes);
        let _ = vfs.chmod(&target, entry.mode & 0o777);
    }
    Ok(())
}

/// Read and validate the mounted image's manifest.
pub fn read_image_manifest(vfs: &MemoryVfs, path: &str) -> Result<ImageManifest, String> {
    if !vfs.exists(path) {
        return Err(format!(
            "webworker host: {path} is missing, so the image records no lowering; rebuild the image"
        ));
    }
    let text = vfs
        .read_to_string(path)
        .map_err(|error| format!("webworker host: {path} cannot be read: {error}"))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("webworker host: {path} is not valid JSON: {error}"))?;
    parse_image_manifest(value, path).map_err(|error| error.to_string())
}

/// Registration of one lazy archive. The current VFS lane does not yet expose
/// deferred-file mounting; this structure is the narrow cross-lane handoff.
#[derive(Debug, Clone, PartialEq)]
pub struct LazyArchiveRegistration {
    pub name: String,
    pub root: String,
    pub files: Vec<(String, u64)>,
    pub url: String,
}

/// Validate and project the manifest's lazy archives. Oracle behavior requires
/// URL-sourced images because bytes provide no location for sibling archives.
pub fn defer_lazy_archives(
    manifest: &ImageManifest,
    root: &str,
    image: &ImageSource,
    location_href: Option<&str>,
) -> Result<Vec<LazyArchiveRegistration>, String> {
    if manifest.lazy.is_empty() {
        return Ok(vec![]);
    }
    let ImageSource::Url(image_url) = image else {
        return Err(
            "webworker host: the image registers lazy archives, which only an image fetched from a URL can locate"
                .into(),
        );
    };
    let base = if let Some(location) = location_href {
        url::Url::parse(location)
            .and_then(|base| base.join(image_url))
            .map_err(|error| error.to_string())?
    } else {
        url::Url::parse(image_url).map_err(|error| error.to_string())?
    };
    manifest
        .lazy
        .iter()
        .map(|archive| {
            let url = base
                .join(&archive.archive)
                .map_err(|error| error.to_string())?
                .as_str()
                .to_owned();
            Ok(LazyArchiveRegistration {
                name: archive.archive.clone(),
                root: root.into(),
                files: archive
                    .files
                    .iter()
                    .map(|file| (file.path.clone(), file.size))
                    .collect(),
                url,
            })
        })
        .collect()
}

/// Loaded-profile fields the worker reads, mirroring app-boot's `Profile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedProfile {
    pub name: String,
    pub dir: String,
    pub patch_path: String,
    pub layers: Vec<LoadedProfileLayer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedProfileLayer {
    pub package_name: String,
}

/// Profile context passed to the booted tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileContext {
    pub name: String,
    pub dir: String,
    pub patch_path: String,
    pub install_anchor: String,
    pub cwd: String,
    pub home: String,
    pub started_bundles: Vec<String>,
    pub overlay_paths: Vec<String>,
    pub telemetry_disabled_env: Option<String>,
}

/// Narrow app-boot seam. Implementations are supplied by the boot lane; method
/// names and arguments mirror the oracle one-to-one.
pub trait AppBootFace {
    fn load_layered_env(&self, bin_name: &str, cwd: &str) -> Value;
    fn load_profile(
        &self,
        bin_name: &str,
        name: &str,
        install_anchor: &str,
        home: &str,
    ) -> Result<LoadedProfile, String>;
    fn report_skipped_bundles(&self, bin_name: &str, profile: &LoadedProfile);
    fn read_profile_patches(
        &self,
        bin_name: &str,
        context: &ProfileContext,
        initial_profile: &LoadedProfile,
    ) -> Vec<Value>;
}

pub struct PreparedProfile {
    pub patches: Vec<Value>,
    pub profile: ProfileContext,
    pub environment: Value,
}

/// Prepare the profile the served launcher would boot, exactly following the
/// oracle ordering: layered env, profile load, skipped-bundle report, root
/// include reset, then patch projection.
pub fn prepare_profile(
    app_boot: &dyn AppBootFace,
    vfs: &mut MemoryVfs,
    manifest: &ImageManifest,
    root: &str,
    env: &BTreeMap<String, String>,
) -> Result<PreparedProfile, String> {
    let Some(installation) = &manifest.installation else {
        return Err(
            "webworker host: the image names no installation manifest, so no profile bundle can resolve; rebuild the image"
                .into(),
        );
    };
    let home = join(&[root, IMAGE_HOME_DIRECTORY]);
    let install_anchor = join(&[root, "node_modules", installation, "package.json"]);
    let environment = app_boot.load_layered_env(BIN_NAME, root);
    let loaded = app_boot.load_profile(BIN_NAME, &manifest.profile, &install_anchor, &home)?;
    app_boot.report_skipped_bundles(BIN_NAME, &loaded);
    vfs.write_text(&join(&[&loaded.dir, "cordis.yml"]), "[]\n")
        .map_err(|error| format!("webworker host: cannot reset profile root includes: {error}"))?;
    let profile = ProfileContext {
        name: loaded.name.clone(),
        dir: loaded.dir.clone(),
        patch_path: loaded.patch_path.clone(),
        install_anchor,
        cwd: root.into(),
        home,
        started_bundles: loaded
            .layers
            .iter()
            .map(|layer| layer.package_name.clone())
            .collect(),
        overlay_paths: vec![],
        telemetry_disabled_env: env.get("DSH_TELEMETRY_DISABLED").cloned(),
    };
    let patches = app_boot.read_profile_patches(BIN_NAME, &profile, &loaded);
    Ok(PreparedProfile {
        patches,
        profile,
        environment,
    })
}

/// One structured log record, as cordis delivers it to an exporter.
#[derive(Debug, Clone, PartialEq)]
pub struct LogMessage {
    pub name: String,
    pub kind: LogKind,
    pub args: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Error,
    Info,
    Warn,
    Debug,
}

/// Console-facing sink installed behind cordis's exporter interface.
pub trait LogConsole {
    fn error(&self, line: &str);
    fn warn(&self, line: &str);
}

/// Exact filtering and line shape of `installLogSink`: warnings and errors
/// only, no colors, level 2, `<name>: <formatted>` output.
pub struct WorkerLogExporter<C: LogConsole> {
    console: C,
}

impl<C: LogConsole> WorkerLogExporter<C> {
    pub fn new(console: C) -> Self {
        Self { console }
    }

    pub fn colors(&self) -> bool {
        false
    }

    pub fn levels(&self) -> Value {
        json!({ "default": 2 })
    }

    pub fn export(&self, message: &LogMessage, formatted: &str) {
        if message.kind != LogKind::Warn && message.kind != LogKind::Error {
            return;
        }
        let line = format!("{}: {formatted}", message.name);
        if message.kind == LogKind::Error {
            self.console.error(&line);
        } else {
            self.console.warn(&line);
        }
    }
}

/// Service lookup seam used for boot-payload assembly.
pub trait HostServices {
    fn collect_index_injections(&self, peer: &str) -> Result<Value, String>;
}

/// Assemble the payload the page bootstrap needs: structured index injections
/// collected from the in-process webserver service, never through the API.
pub fn read_boot_payload(
    web_server: Option<&dyn HostServices>,
    peer: &str,
) -> Result<Value, String> {
    let Some(web_server) = web_server else {
        return Err(
            "webworker host: no webServer service, so the page cannot receive its boot injections"
                .into(),
        );
    };
    Ok(json!({ "injections": web_server.collect_index_injections(peer)? }))
}

/// Tunnel port facade. The transport lane owns the actual frame protocol.
pub trait TunnelPort {
    fn post_message(&self, message: Value, transfer: Vec<Value>);
}

/// Construction inputs for [`WorkerHost`].
pub struct WorkerHostOptions {
    pub static_modules: BTreeMap<String, StaticModuleFactory>,
    pub static_module_prefixes: BTreeMap<String, StaticModuleFactory>,
    pub image: ImageSource,
    pub overlays: Vec<ImageSource>,
    pub root: Option<String>,
    pub cmdline_args: Option<Vec<String>>,
    pub port: Option<u16>,
    pub env: BTreeMap<String, String>,
    pub manifest_path: Option<String>,
    pub privileged_methods: HashSet<String>,
    pub unary_api_lane: Option<String>,
    pub location_href: Option<String>,
    /// Dynamic process-global provider owned by the process-shim lane. The
    /// static `node:process` factories read through this closure at require time.
    pub process_global: Option<Arc<dyn Fn() -> Value + Send + Sync>>,
    /// JavaScript evaluator bridge required for non-JSON image modules.
    pub module_evaluator: Option<Rc<dyn ModuleEvaluator>>,
    /// Pre-attached tunnel server implementation. When absent, messages queue
    /// in the host handle so pre-boot traffic is not dropped.
    pub tunnel: Option<Rc<dyn TunnelServerFace>>,
}

impl Default for WorkerHostOptions {
    fn default() -> Self {
        Self {
            static_modules: BTreeMap::new(),
            static_module_prefixes: BTreeMap::new(),
            image: ImageSource::Bytes(vec![]),
            overlays: vec![],
            root: None,
            cmdline_args: None,
            port: None,
            env: BTreeMap::new(),
            manifest_path: None,
            privileged_methods: HashSet::new(),
            unary_api_lane: None,
            location_href: None,
            process_global: None,
            module_evaluator: None,
            tunnel: None,
        }
    }
}

/// Mounted state produced before app boot. This is deliberately explicit so a
/// failed boot cannot pretend the tree is active.
pub struct MountedWorkerImage {
    pub vfs: MemoryVfs,
    pub manifest: ImageManifest,
    pub lazy_archives: Vec<LazyArchiveRegistration>,
    pub root: String,
    pub env: BTreeMap<String, String>,
    pub cmdline_args: Vec<String>,
}

/// Mount the base image and ordered overlays, install default directories and
/// environment, then validate the lowering manifest. This is the synchronous
/// half of the oracle's `WorkerHost.start` up to module-loader construction.
pub fn mount_worker_image(
    options: &WorkerHostOptions,
    fetcher: Option<&dyn ImageFetcher>,
) -> Result<MountedWorkerImage, String> {
    let root = options.root.clone().unwrap_or_else(|| DEFAULT_ROOT.into());
    let port = options.port.unwrap_or(DEFAULT_PORT);
    let home = join(&[&root, IMAGE_HOME_DIRECTORY]);
    let mut env = BTreeMap::from([
        ("DSH_HOME".to_owned(), home.clone()),
        ("HOME".to_owned(), home),
    ]);
    for (key, value) in &options.env {
        env.insert(key.clone(), value.clone());
    }

    let bytes = read_image(&options.image, fetcher)?;
    let mut mounted = load_vfs_image(&bytes, &root, MemoryVfs::new())?;
    for overlay in &options.overlays {
        let overlay_bytes = read_image(overlay, fetcher)?;
        load_vfs_overlay(&overlay_bytes, &root, &mut mounted)?;
    }
    for directory in IMAGE_EMPTY_DIRECTORIES {
        mounted.seed_directory(&join(&[&root, directory.trim_end_matches('/')]));
    }

    let manifest_path = options
        .manifest_path
        .clone()
        .unwrap_or_else(|| join(&[&root, IMAGE_MANIFEST_PATH]));
    let manifest = read_image_manifest(&mounted, &manifest_path)?;
    let lazy_archives = defer_lazy_archives(
        &manifest,
        &root,
        &options.image,
        options.location_href.as_deref(),
    )?;
    let cmdline_args = options.cmdline_args.clone().unwrap_or_else(|| {
        vec![
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string(),
            "--no-open".into(),
        ]
    });
    Ok(MountedWorkerImage {
        vfs: mounted,
        manifest,
        lazy_archives,
        root,
        env,
        cmdline_args,
    })
}

/// Transport-lane server facade. The worker host queues or forwards messages
/// through this contract without owning the tunnel wire protocol.
pub trait TunnelServerFace {
    fn handle_message(&self, data: Value);
    fn fail(&self, reason: &str);
}

/// Booted-tree facade returned by the app/boot integration lane.
pub trait BootedTree {
    fn dispose(&self) -> Result<(), String>;
}

/// Boot integration seam. It receives the mounted VFS, active loader, exact
/// command line, environment, and manifest after all image validation succeeds.
pub trait WorkerBootDriver {
    fn boot(
        &self,
        mounted: &mut MountedWorkerImage,
        vfs: &Rc<RefCell<MemoryVfs>>,
        loader: &WorkerModuleLoader,
        options: &WorkerHostOptions,
    ) -> Result<Box<dyn BootedTree>, String>;
}

fn process_global_slot() -> &'static std::sync::RwLock<Value> {
    static SLOT: std::sync::OnceLock<std::sync::RwLock<Value>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::RwLock::new(Value::Null))
}

/// Install the process shim object projected as a JavaScript-value facade.
/// The process-shim lane owns construction; this host only owns the static
/// module factories' dynamic read ordering.
pub fn install_process_global_value(value: Value) {
    *process_global_slot()
        .write()
        .expect("process global poisoned") = value;
}

pub fn process_global_value() -> Value {
    process_global_slot()
        .read()
        .expect("process global poisoned")
        .clone()
}

enum WorkerHostState {
    Created,
    Booted(Box<dyn BootedTree>),
    Failed(String),
    Disposed,
}

/// Two-phase worker host. Construction is synchronous and does not touch the
/// image; `handle_message` is safe before `start`, matching the oracle. Boot is
/// explicit and fails loudly when the native app-boot lane is not attached.
struct WorkerHostInner {
    options: WorkerHostOptions,
    state: RefCell<WorkerHostState>,
    queued_messages: RefCell<Vec<Value>>,
    vfs: RefCell<Option<Rc<RefCell<MemoryVfs>>>>,
    modules: RefCell<Option<WorkerModuleLoader>>,
}

/// Cloneable worker-host handle. Clones name one shared boot state, matching
/// the one object a browser message callback and caller both hold.
#[derive(Clone)]
pub struct WorkerHost {
    inner: Rc<WorkerHostInner>,
}

impl WorkerHost {
    pub fn new(options: WorkerHostOptions) -> Self {
        Self {
            inner: Rc::new(WorkerHostInner {
                options,
                state: RefCell::new(WorkerHostState::Created),
                queued_messages: RefCell::new(vec![]),
                vfs: RefCell::new(None),
                modules: RefCell::new(None),
            }),
        }
    }

    /// Feed one postMessage payload; messages arriving before a tunnel lane is
    /// attached queue rather than being dropped.
    pub fn handle_message(&self, data: Value) {
        if let Some(tunnel) = &self.inner.options.tunnel {
            tunnel.handle_message(data);
        } else {
            self.inner.queued_messages.borrow_mut().push(data);
        }
    }

    pub fn queued_messages(&self) -> Vec<Value> {
        self.inner.queued_messages.borrow().clone()
    }

    /// Mount and boot. This synchronous native projection preserves oracle
    /// ordering exactly through loader activation; asynchronous transport and
    /// Cordis scheduling belong to their lane implementations.
    pub fn start(
        &self,
        fetcher: Option<&dyn ImageFetcher>,
        boot_driver: Option<&dyn WorkerBootDriver>,
    ) -> Result<(), String> {
        if matches!(&*self.inner.state.borrow(), WorkerHostState::Booted(_)) {
            return Ok(());
        }
        let outcome = self.start_inner(fetcher, boot_driver);
        if let Err(reason) = &outcome {
            if let Some(tunnel) = &self.inner.options.tunnel {
                tunnel.fail(reason);
            }
            *self.inner.state.borrow_mut() = WorkerHostState::Failed(reason.clone());
        }
        outcome
    }

    fn start_inner(
        &self,
        fetcher: Option<&dyn ImageFetcher>,
        boot_driver: Option<&dyn WorkerBootDriver>,
    ) -> Result<(), String> {
        let mut mounted = mount_worker_image(&self.inner.options, fetcher)?;
        let mut static_modules = self.inner.options.static_modules.clone();
        for key in ["node:process", "process"] {
            let process_global = self.inner.options.process_global.clone();
            static_modules.entry(key.into()).or_insert_with(move || {
                Arc::new(move || {
                    process_global
                        .as_ref()
                        .map_or_else(process_global_value, |provider| provider())
                }) as StaticModuleFactory
            });
        }
        let vfs = Rc::new(RefCell::new(std::mem::replace(
            &mut mounted.vfs,
            MemoryVfs::new(),
        )));
        let loader = WorkerModuleLoader::new(
            vfs.clone(),
            Some(&mounted.root),
            static_modules,
            self.inner.options.static_module_prefixes.clone(),
            None,
            self.inner.options.module_evaluator.clone(),
        );
        set_active_module_loader(loader.clone());
        let Some(boot_driver) = boot_driver else {
            return Err(
                "webworker host: native app boot driver is not installed; the boot lane must attach a WorkerBootDriver"
                    .into(),
            );
        };
        let tree = boot_driver.boot(&mut mounted, &vfs, &loader, &self.inner.options)?;
        *self.inner.vfs.borrow_mut() = Some(vfs);
        *self.inner.modules.borrow_mut() = Some(loader);
        *self.inner.state.borrow_mut() = WorkerHostState::Booted(tree);
        Ok(())
    }

    /// Dispose the tree; tunnel failure publication remains transport-owned.
    pub fn stop(&self) -> Result<(), String> {
        if let Some(tunnel) = &self.inner.options.tunnel {
            tunnel.fail("webworker host: the tree was disposed");
        }
        let state = std::mem::replace(
            &mut *self.inner.state.borrow_mut(),
            WorkerHostState::Disposed,
        );
        match state {
            WorkerHostState::Booted(tree) => tree.dispose(),
            _ => Ok(()),
        }
    }

    pub fn vfs(&self) -> Option<Rc<RefCell<MemoryVfs>>> {
        self.inner.vfs.borrow().clone()
    }

    pub fn modules(&self) -> Option<WorkerModuleLoader> {
        self.inner.modules.borrow().clone()
    }

    pub fn failure_reason(&self) -> Option<String> {
        match &*self.inner.state.borrow() {
            WorkerHostState::Failed(reason) => Some(reason.clone()),
            _ => None,
        }
    }
}

/// Build the worker host without touching the network or image.
pub fn create_worker_host(options: WorkerHostOptions) -> WorkerHost {
    WorkerHost::new(options)
}

/// Platform message-source seam for the `startWorkerHost` convenience. Native
/// hosts install a callback that forwards the exact untyped payload.
pub trait WorkerMessageChannel {
    fn install_message_handler(&self, handler: Box<dyn Fn(Value)>) -> Result<(), String>;
}

/// Install the message handler before boot begins, then start the host. Unlike
/// browser `addEventListener`, Rust has no ambient worker scope; callers outside
/// an embedder-provided channel must pass one explicitly and receive the same
/// loud failure otherwise.
pub fn start_worker_host(
    options: WorkerHostOptions,
    channel: Option<&dyn WorkerMessageChannel>,
    fetcher: Option<&dyn ImageFetcher>,
    boot_driver: Option<&dyn WorkerBootDriver>,
) -> Result<WorkerHost, String> {
    let host = create_worker_host(options);
    let Some(channel) = channel else {
        return Err(
            "webworker host: no message source; pass options.channel outside a dedicated worker"
                .into(),
        );
    };
    let callback_host = host.clone();
    channel.install_message_handler(Box::new(move |data| {
        callback_host.handle_message(data);
    }))?;
    host.start(fetcher, boot_driver)?;
    Ok(host)
}

/// Exact global-channel failure used outside a dedicated worker.
pub fn require_global_port_error() -> &'static str {
    "webworker host: no channel; pass options.channel outside a dedicated worker"
}

/// Exact start failure used when no message source exists.
pub fn no_message_source_error() -> &'static str {
    "webworker host: no message source; pass options.channel outside a dedicated worker"
}

/// Boot diagnostic emitted after tree activation. Kept as a function so the
/// exact dynamic text is tested independently of the transport lane.
pub fn tree_active_diagnostic(
    modules: usize,
    overlays: usize,
    lazy_archives: usize,
    als_causality: bool,
    lowering_version: &str,
) -> String {
    format!(
        "webworker host: tree active (modules={modules}, data overlays={overlays}, lazy archives={lazy_archives}, direct lane=connection.createSharedFetchHandler, als causality={}, image lowering={lowering_version})",
        if als_causality {
            "snapshot/restore"
        } else {
            "inert"
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u052b::image_gzip::compress_image;
    use crate::units::u052b::tar::pack_tar;

    struct FailingFetcher;
    impl ImageFetcher for FailingFetcher {
        fn fetch(&self, _url: &str) -> Result<ImageResponse, String> {
            Ok(ImageResponse {
                status: 404,
                body: None,
            })
        }
    }

    #[test]
    fn image_bytes_must_be_gzip() {
        let error = read_image(&ImageSource::Bytes(b"not gzip".to_vec()), None).unwrap_err();
        assert!(error.contains("not the gzip-compressed tar"));
    }

    #[test]
    fn image_fetch_error_is_exactly_scoped() {
        let error = read_image(
            &ImageSource::Url("https://preview.test/image.tar.gz".into()),
            Some(&FailingFetcher),
        )
        .unwrap_err();
        assert_eq!(
            error,
            "webworker host: image fetch failed with 404 for https://preview.test/image.tar.gz"
        );
    }

    #[test]
    fn image_mount_rejects_absolute_entries() {
        let archive = pack_tar(&[("/evil".into(), b"x".to_vec())]).unwrap();
        let error = load_vfs_image(&archive, "/dsh", MemoryVfs::new()).unwrap_err();
        assert_eq!(
            error,
            "webworker vfs: image entry must be relative to /dsh, received \"/evil\""
        );
    }

    #[test]
    fn overlay_confines_entries_to_data_directories() {
        let archive = pack_tar(&[("node_modules/pkg/x.js".into(), b"x".to_vec())]).unwrap();
        let error = load_vfs_overlay(&archive, "/dsh", &mut MemoryVfs::new()).unwrap_err();
        assert!(error.contains("overlay entry must stay under home/ or workspace"));
    }

    #[test]
    fn overlay_file_cannot_replace_directory() {
        let mut vfs = MemoryVfs::new();
        vfs.seed_directory("/dsh/home/existing");
        let archive = pack_tar(&[("home/existing".into(), b"x".to_vec())]).unwrap();
        let error = load_vfs_overlay(&archive, "/dsh", &mut vfs).unwrap_err();
        assert_eq!(
            error,
            "webworker vfs: overlay file cannot replace directory \"/dsh/home/existing\""
        );
    }

    #[test]
    fn compressed_image_mounts_through_seed_tar() {
        let archive = pack_tar(&[("home/note.txt".into(), b"hello".to_vec())]).unwrap();
        let image = compress_image(&archive).unwrap();
        let bytes = read_image(&ImageSource::Bytes(image), None).unwrap();
        let vfs = load_vfs_image(&bytes, "/dsh", MemoryVfs::new()).unwrap();
        assert_eq!(vfs.read_to_string("/dsh/home/note.txt").unwrap(), "hello");
    }

    #[test]
    fn boot_payload_requires_webserver() {
        assert_eq!(
            read_boot_payload(None, "browser").unwrap_err(),
            "webworker host: no webServer service, so the page cannot receive its boot injections"
        );
    }

    #[test]
    fn diagnostic_text_is_exact() {
        assert_eq!(
            tree_active_diagnostic(7, 2, 1, true, "v1"),
            "webworker host: tree active (modules=7, data overlays=2, lazy archives=1, direct lane=connection.createSharedFetchHandler, als causality=snapshot/restore, image lowering=v1)"
        );
    }
    fn manifest_with_lazy() -> ImageManifest {
        ImageManifest {
            root: "/dsh".into(),
            profile: "web".into(),
            installation: Some("@deepseek-ai/dsh".into()),
            lowered: crate::units::u052a::image_layout::LOWERING_VERSION.into(),
            javascript_entries: 1,
            visited_entries: 1,
            rewritten_entries: 1,
            lazy: vec![crate::units::u052a::image_manifest::ImageLazyArchive {
                archive: "archives/extra.tar.gz".into(),
                files: vec![crate::units::u052a::image_manifest::ImageLazyFile {
                    path: "workspace/blob.bin".into(),
                    size: 12,
                }],
            }],
        }
    }

    #[test]
    fn lazy_archives_require_url_images_and_resolve_beside_image() {
        let byte_error = defer_lazy_archives(
            &manifest_with_lazy(),
            "/dsh",
            &ImageSource::Bytes(vec![]),
            None,
        )
        .unwrap_err();
        assert_eq!(
            byte_error,
            "webworker host: the image registers lazy archives, which only an image fetched from a URL can locate"
        );
        let registrations = defer_lazy_archives(
            &manifest_with_lazy(),
            "/dsh",
            &ImageSource::Url("https://preview.test/images/base.tar.gz".into()),
            None,
        )
        .unwrap();
        assert_eq!(registrations.len(), 1);
        assert_eq!(
            registrations[0].url,
            "https://preview.test/images/archives/extra.tar.gz"
        );
        assert_eq!(
            registrations[0].files,
            vec![("workspace/blob.bin".into(), 12)]
        );
    }

    struct FakeAppBoot {
        loaded: LoadedProfile,
    }

    impl AppBootFace for FakeAppBoot {
        fn load_layered_env(&self, bin_name: &str, cwd: &str) -> Value {
            assert_eq!(bin_name, BIN_NAME);
            assert_eq!(cwd, "/dsh");
            json!({"layered": true})
        }

        fn load_profile(
            &self,
            bin_name: &str,
            name: &str,
            install_anchor: &str,
            home: &str,
        ) -> Result<LoadedProfile, String> {
            assert_eq!(bin_name, BIN_NAME);
            assert_eq!(name, "web");
            assert_eq!(
                install_anchor,
                "/dsh/node_modules/@deepseek-ai/dsh/package.json"
            );
            assert_eq!(home, "/dsh/home");
            Ok(self.loaded.clone())
        }

        fn report_skipped_bundles(&self, _bin_name: &str, _profile: &LoadedProfile) {}

        fn read_profile_patches(
            &self,
            _bin_name: &str,
            context: &ProfileContext,
            _initial_profile: &LoadedProfile,
        ) -> Vec<Value> {
            vec![json!({"dir": context.dir})]
        }
    }

    #[test]
    fn prepare_profile_orders_app_boot_and_resets_root_includes() {
        let mut vfs = MemoryVfs::new();
        vfs.seed_directory("/dsh/home/profiles/web");
        let app_boot = FakeAppBoot {
            loaded: LoadedProfile {
                name: "web".into(),
                dir: "/dsh/home/profiles/web".into(),
                patch_path: "/dsh/home/profiles/web/patch.yml".into(),
                layers: vec![LoadedProfileLayer {
                    package_name: "@deepseek-ai/dsh-profile-web".into(),
                }],
            },
        };
        let env = BTreeMap::from([("DSH_TELEMETRY_DISABLED".into(), "1".into())]);
        let prepared =
            prepare_profile(&app_boot, &mut vfs, &manifest_with_lazy(), "/dsh", &env).unwrap();
        assert_eq!(
            vfs.read_to_string("/dsh/home/profiles/web/cordis.yml")
                .unwrap(),
            "[]\n"
        );
        assert_eq!(
            prepared.profile.started_bundles,
            vec!["@deepseek-ai/dsh-profile-web"]
        );
        assert_eq!(
            prepared.profile.telemetry_disabled_env.as_deref(),
            Some("1")
        );
        assert_eq!(prepared.environment, json!({"layered": true}));
    }
    #[test]
    fn image_and_overlay_apply_entries_before_a_later_failure_like_the_oracle() {
        let archive = pack_tar(&[
            ("home/before.txt".into(), b"kept".to_vec()),
            ("/evil".into(), b"x".to_vec()),
        ])
        .unwrap();
        let mut base_vfs = MemoryVfs::new();
        assert!(load_vfs_image_in_place(&archive, "/dsh", &mut base_vfs).is_err());
        assert_eq!(
            base_vfs.read_to_string("/dsh/home/before.txt").unwrap(),
            "kept"
        );
        let overlay = pack_tar(&[
            ("home/before.txt".into(), b"kept".to_vec()),
            ("../evil".into(), b"x".to_vec()),
        ])
        .unwrap();
        let mut vfs = MemoryVfs::new();
        assert!(load_vfs_overlay(&overlay, "/dsh", &mut vfs).is_err());
        assert_eq!(vfs.read_to_string("/dsh/home/before.txt").unwrap(), "kept");
    }
}
