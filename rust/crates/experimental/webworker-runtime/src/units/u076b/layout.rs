//! Image-layout and storage-path contracts from the webworker runtime.

use serde_json::{Value, json};

/// Default virtual root; the runtime mounts the image here unless told otherwise.
pub const DEFAULT_ROOT: &str = "/dsh";
/// Leaf name of the packed base image.
pub const IMAGE_FILE_NAME: &str = "vfs-image.tar.gz";
/// Image path of the manifest read before wrapping a module.
pub const IMAGE_MANIFEST_PATH: &str = "config/vfs-manifest.json";
/// Directory holding lazy chunk archives beside the base image URL.
pub const IMAGE_LAZY_DIRECTORY: &str = "lazy";
/// Home directory under the image root.
pub const IMAGE_HOME_DIRECTORY: &str = "home";
/// Working directories every image carries empty.
pub const IMAGE_EMPTY_DIRECTORIES: [&str; 3] = ["home/", "workspace/", "tmp/"];
/// Top-level directories an overlay archive may populate.
pub const IMAGE_OVERLAY_DIRECTORIES: [&str; 2] = ["home", "workspace"];
/// Identity of the lowered code shape. Exact oracle value.
pub const LOWERING_VERSION: &str = "dsh-worker-transform/1";
/// Free variables a lowered body expects from its wrapper, in order.
pub const WRAPPER_PARAMS: [&str; 7] = [
    "exports",
    "require",
    "module",
    "__filename",
    "__dirname",
    "__dsh$meta",
    "__als",
];

/// Config fields the Worker requires on Loader rows, by row id.
pub static PLATFORM_ENTRY_CONFIG: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    json!({
        "session-persistence-jsonl": { "compression": "none" }
    })
});

/// Owned copy of [`PLATFORM_ENTRY_CONFIG`] for callers that mutate or serialize it.
pub fn platform_entry_config() -> Value {
    (*PLATFORM_ENTRY_CONFIG).clone()
}

/// Virtual filesystem root; `process.cwd()` and every absolute path start here.
pub const DSH_ROOT: &str = "/dsh";
/// Durable-state directory inside the image.
pub const DSH_HOME: &str = "/dsh/home";
/// Flat, symlink-free package tree resolved by the worker module loader.
pub const DSH_NODE_MODULES: &str = "/dsh/node_modules";
/// Image configuration directory.
pub const DSH_CONFIG: &str = "/dsh/config";
/// Default empty workspace directory.
pub const DSH_WORKSPACE: &str = "/dsh/workspace";
/// Temporary directory reported by `os.tmpdir()`.
pub const DSH_TMP: &str = "/dsh/tmp";
