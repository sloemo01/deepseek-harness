# Rust browser web UI

The browser product slice is a Rust/Leptos client compiled to WebAssembly and a
Rust/Axum host. There is no handwritten JavaScript, TypeScript, React, Electron,
or WebView runtime. The only JavaScript artifact in the served dist is glue
produced by `wasm-bindgen`, with its hash-addressed module bootstrap appended by
the Rust build tool.

## Build the browser client

From `rust/`:

```sh
cargo run -p dsh-app-web --bin dsh-web-build
```

This runs `cargo build -p dsh-client-web --target wasm32-unknown-unknown
--release`, invokes the `wasm-bindgen` CLI, hashes the generated glue/WASM/CSS
assets, and writes a complete static dist to `apps/web/dist` by default. Use
`--dist <directory>` or `DSH_WEB_DIST` to choose another output. `--profile dev`
(or `DSH_WEB_BUILD_PROFILE=dev`) selects a debug WASM build.

The machine must have the `wasm32-unknown-unknown` Rust target and a
`wasm-bindgen` CLI matching the Cargo lockfile's `wasm-bindgen` crate version.
If needed, install it with `cargo install wasm-bindgen-cli --locked`; the binary
is local build tooling and is never committed or served as a runtime.

## Launch the host

From `rust/`:

```sh
cargo run -p dsh-app-web --bin dsh-web -- --port 0
```

The launcher prints the exact token-bearing URL, for example
`dsh web: http://127.0.0.1:49152/?token=...`. Open that URL exactly as printed;
the token bootstraps the browser cookie. Press Ctrl+C for graceful shutdown.

Configuration is available through CLI flags or environment variables:

| CLI | Environment | Default |
| --- | --- | --- |
| `--host <ipv4-or-ipv6>` | `DSH_WEB_HOST` | `127.0.0.1` |
| `--port <port>` | `DSH_WEB_PORT` | `3080` |
| `--dist <directory>` | `DSH_WEB_DIST` | `apps/web/dist` |
| `--trusted-host <authority>` | none | none |

Wildcard bind addresses such as `0.0.0.0` and `::` are rejected before a socket
is opened. Plain HTTP is loopback by default; concrete non-loopback binds are
intended only for a trusted reverse-proxy/network deployment. TLS termination is
not yet wired into this Rust launcher.

## Current backend boundary

The launcher installs the real browser admission/cookie flow, static dist
fallback, unary `/api` envelope transport, and `/api/remote.mux` stream carrier.
Its Gateway dispatcher currently has no product controller methods registered:
the Rust controller crates exist, but the migration does not yet contain the
composition layer that registers workspace/session/job settings methods into
`TypertGatewayDispatcher`. Consequently the UI shell can load, while product
data RPCs fail with remote `gateway/no-method`-style errors rather than being
faked. That registration seam is the remaining backend integration blocker.
