# Rust and GPUI migration

This directory is the Rust rewrite of DeepSeek Harness. The migration goal is behavioral parity with the TypeScript implementation, including the desktop product's GPUI-native pixel-for-pixel UI.

## Layout

- `crates/prelude`: shared async/serialization/error dependency surface for migration crates.
- `crates/ui-prelude`: shared GPUI dependency surface for migrated client crates.
- `crates/core`: core session, event, agent, tool, identifier, and error vocabulary.
- `crates/cordis`: reversible plugin-composition substrate.
- `crates/host`: HTTP/RPC/stream host server.
- `apps/dsh`: Rust command-line host executable.
- `apps/dsh-gpui`: GPUI desktop executable.
- `crates/<group>/<package>`: generated migration crates corresponding to `packages/<group>/<package>`.
- `apps/<app>` and `python/<project>`: generated migration crates for application and Python-runtime surfaces.
- `migration/manifest.json`: deterministic 169 implementation-unit ownership map used by the 200-agent migration workflow.
- `tools/generate_scaffold.py`: scaffold and manifest generator.

## Migration ownership rules

1. Implementation agents own only the generated `src/units/uNNN/` directories listed in `migration/manifest.json` for their unit.
2. Agents must not edit shared workspace files, another unit directory, or the original TypeScript implementation.
3. Every implementation must preserve externally visible behavior, wire protocols, persistence formats, UI copy, layout, keyboard behavior, and streaming behavior from its assigned TypeScript source files.
4. UI migration targets GPUI directly. Do not embed a browser, WebView, Electron, React, or TypeScript runtime as the product UI.
5. Integration agents may refactor `units` compatibility modules into idiomatic crate modules after the assigned behavior compiles.

## Scaffold checks

```sh
cargo check -p dsh
cargo check -p dsh-gpui
```

The full workspace is intentionally broad while generated migration crates are placeholders. Integration should prefer focused package checks until the module graph is stable.
