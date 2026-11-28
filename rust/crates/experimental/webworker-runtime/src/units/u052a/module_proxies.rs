//! Static module replacement tables. Exact keys win; longest prefixes win among prefix entries.

use std::collections::BTreeMap;
use std::sync::OnceLock;

pub fn module_proxies() -> &'static BTreeMap<&'static str, &'static str> {
    static VALUE: OnceLock<BTreeMap<&'static str, &'static str>> = OnceLock::new();
    VALUE.get_or_init(|| {
        BTreeMap::from([
            ("assert", "node:assert"),
            ("assert/strict", "node:assert/strict"),
            ("async_hooks", "node:async_hooks"),
            ("buffer", "node:buffer"),
            ("child_process", "node:child_process"),
            ("crypto", "node:crypto"),
            ("events", "node:events"),
            ("fs", "node:fs"),
            ("fs/promises", "node:fs/promises"),
            ("http", "node:http"),
            ("module", "node:module"),
            ("os", "node:os"),
            ("path", "node:path"),
            ("perf_hooks", "node:perf_hooks"),
            ("stream", "node:stream"),
            ("stream/promises", "node:stream/promises"),
            ("string_decoder", "node:string_decoder"),
            ("timers/promises", "node:timers/promises"),
            ("tty", "node:tty"),
            ("url", "node:url"),
            ("util", "node:util"),
            ("util/types", "node:util/types"),
            ("zlib", "node:zlib"),
            ("dns/promises", "mock:dns/promises"),
            ("https", "mock:https"),
            ("net", "mock:net"),
            ("repl", "mock:repl"),
            ("sqlite", "mock:sqlite"),
            ("vm", "mock:vm"),
            ("worker_threads", "mock:worker_threads"),
            ("execa", "external:execa"),
            ("got", "external:got"),
            ("node-pty", "external:node-pty"),
            ("sharp", "external:sharp"),
            ("ws", "external:ws"),
            ("koffi", "external:koffi"),
        ])
    })
}

pub fn module_proxy_prefixes() -> &'static BTreeMap<&'static str, &'static str> {
    static VALUE: OnceLock<BTreeMap<&'static str, &'static str>> = OnceLock::new();
    VALUE.get_or_init(|| {
        BTreeMap::from([
            (
                "@deepseek-ai/node-addon-system",
                "external:node-addon-system",
            ),
            (
                "@deepseek-ai/node-addon-require-builtin",
                "external:node-addon-require-builtin",
            ),
            ("@xterm/", "external:xterm"),
        ])
    })
}

pub const REPLACED_EXTERNAL_PACKAGES: [&str; 13] = [
    "execa",
    "got",
    "koffi",
    "node-pty",
    "sharp",
    "ws",
    "@deepseek-ai/node-addon-system",
    "@deepseek-ai/node-addon-require-builtin",
    "@xterm/xterm",
    "@xterm/addon-fit",
    "@xterm/addon-web-links",
    "libreoffice-kit",
    "pi-ai",
];
