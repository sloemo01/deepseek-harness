//! Browser-safe `node:os` vocabulary and host-derived values.

use serde_json::{Value, json};

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x64"
    } else {
        "unknown"
    }
}

pub fn eol() -> &'static str {
    "\n"
}
pub fn tmpdir() -> &'static str {
    "/tmp"
}
pub fn homedir() -> &'static str {
    "/home"
}
pub fn hostname() -> &'static str {
    "webworker"
}
pub fn machine() -> &'static str {
    arch()
}
pub fn release() -> &'static str {
    "0.0.0"
}
pub fn version() -> &'static str {
    "webworker"
}
pub fn os_type() -> &'static str {
    if platform() == "darwin" {
        "Darwin"
    } else if platform() == "win32" {
        "Windows_NT"
    } else {
        "Linux"
    }
}

pub fn cpus() -> Value {
    let count = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    let cpu = json!({"model":"virtual cpu","speed":0,"times":{"user":0,"nice":0,"sys":0,"idle":0,"irq":0}});
    Value::Array(vec![cpu; count])
}

pub fn network_interfaces() -> Value {
    json!({})
}
pub fn totalmem() -> u64 {
    0
}
pub fn freemem() -> u64 {
    0
}
pub fn uptime() -> f64 {
    0.0
}
pub fn loadavg() -> [f64; 3] {
    [0.0, 0.0, 0.0]
}
