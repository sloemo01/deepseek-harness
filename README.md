# DeepSeek Harness GPUI Rewrite

> **Work in progress:** this repository is an experimental native Rust rewrite of [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness). It is **not yet a complete or drop-in replacement**. Expect incomplete features, breaking changes, unstable behavior, and rapid forceful iteration while implementation, integration, and parity validation continue.

## Planned product

The goal is an indistinguishable full DeepSeek Harness clone rebuilt around Rust:

- **Native Rust backend** for sessions, agents, tools, workflows, subagents, skills, persistence, terminals, workspace files, models, providers, settings, accounts, permissions, and plugin orchestration.
- **Native GPUI desktop application** targeting pixel-for-pixel and behavior-for-behavior parity with the original desktop UI, including icons, fonts, themes, locales, keyboard/mouse behavior, Settings, More, General, model/provider settings, agent presets, built-in plugins, branching, transcript usage popovers, and workspace surfaces.
- **Rust browser web UI** written in Rust, compiled to WebAssembly, and served by a Rust Axum backend. The planned browser client uses Leptos/WASM and the same backend/session/protocol as the desktop app.
- **No Electron, React, Vite, WebView shell, or TypeScript runtime in the shipped product.** The original TypeScript tree is present only temporarily as the migration oracle.

## Plugin compatibility plan

DeepSeek Harness's everything-is-a-plugin architecture is in scope. Core and built-in plugins are being reimplemented in native Rust. Existing and third-party `cordis.yml` / `!!js` plugins are planned to run through a narrow JavaScript compatibility bridge with API shims; plugins that depend on unusual Node or Electron internals may require additional shims, and those gaps are treated as parity defects.

## Operational hardening plan

The rewrite is explicitly designed around user-reported operational pain in the original application, especially memory and process behavior:

- bounded host history and request residency;
- bounded persistence, cold search, indexing, and rebuild work;
- bounded transcript, terminal, catalog, scrollback, media, and diagnostic memory;
- byte-based stream backpressure and cancellation propagation;
- supervised process-tree ownership, cleanup, shutdown, and interrupted-session recovery;
- lower idle CPU, no production development polling, and observable memory/queue/pressure diagnostics.

The detailed operational requirements are in [oom-and-operational-issue-research.md](rust/migration/fusion/oom-and-operational-issue-research.md).

## Migration and validation plan

- TypeScript/React source, tests, styles, assets, locales, and running UI behavior are treated as the parity oracle.
- A deterministic TypeScript-to-Rust extraction pipeline generates machine-readable IR, type/function skeletons, JSX maps, and conversion bundles for implementation lanes.
- UI logic is being separated into platform-neutral state/view models so GPUI and Leptos adapters do not diverge.
- Validation includes Rust compile/format checks, oracle-derived behavior tests, Settings/More/plugin/model parity matrices, placeholder/shallow-port scans, browser security checks, keyless session replay, and end-to-end desktop/browser recordings.
- The TypeScript oracle tree will be removed or isolated after migration validation, leaving the repository overwhelmingly Rust.

## Current status

This is **not ready for users yet**. Large portions of the Rust implementation exist, but central application wiring, feature completion, plugin compatibility, web UI implementation, and final parity validation are still active. Use the upstream [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) repository for the current supported product.

## Original project

DeepSeek Harness (`dsh`) is an open-source agent harness developed by [DeepSeek AI](https://deepseek.com), built on an everything-is-a-plugin architecture and powered by [Cordis](https://github.com/cordiverse/cordis). This repository preserves the original project license and attribution while experimenting with a native Rust implementation.

## License

[MIT](LICENSE)

Third-party dependencies and their licenses are disclosed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
