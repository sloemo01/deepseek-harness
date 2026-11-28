//! Virtual filesystem image layout contract shared by packer, host, and worker.

use serde_json::{Value, json};

pub const DEFAULT_ROOT: &str = "/dsh";
pub const IMAGE_FILE_NAME: &str = "vfs-image.tar.gz";
pub const IMAGE_MANIFEST_PATH: &str = "config/vfs-manifest.json";
pub const IMAGE_LAZY_DIRECTORY: &str = "lazy";
pub const IMAGE_HOME_DIRECTORY: &str = "home";
pub const IMAGE_EMPTY_DIRECTORIES: [&str; 3] = ["home/", "workspace/", "tmp/"];
pub const IMAGE_OVERLAY_DIRECTORIES: [&str; 2] = ["home", "workspace"];
pub const LOWERING_VERSION: &str = "dsh-webworker-lowering-v1";
pub const WRAPPER_PARAMS: [&str; 7] = [
    "exports",
    "require",
    "module",
    "__filename",
    "__dirname",
    "import_meta",
    "__als",
];

pub fn platform_entry_config() -> Value {
    json!({
        "linux": { "shell": "/bin/sh", "xdgOpen": "xdg-open" },
        "darwin": { "shell": "/bin/sh", "xdgOpen": "open" },
        "win32": { "shell": "cmd.exe", "xdgOpen": "start" }
    })
}
