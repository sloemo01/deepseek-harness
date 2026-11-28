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

The rewrite is explicitly designed around user-reported operational pain in the original application, especially memory and process behavior. The hard product target is a base/light-use native application below **150 MiB RSS**, with no uncontrolled memory spillover or hidden growth:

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

## Current progress

This is **not ready for users yet**, but the rewrite has moved beyond a scaffold:

- the Rust workspace contains the migrated backend, session/persistence, tool, provider, plugin, workspace, terminal, settings, chat, and GPUI/Web UI crate families;
- the native GPUI application shell and the Rust/Leptos/WASM browser shell exist and share the Rust backend direction;
- workspace/session creation, listing, rename/follow behavior, persistence foundations, session projections, live Agent objects, controller facades, token accounting, and large parts of the settings/workspace/terminal/plugin surface are implemented in Rust;
- production composer execution is wired through the Rust `session/prompt` → agent facade → AgentLoop path and has been smoke-tested against NVIDIA NIM using `nvidia/nemotron-3.5-bolt-e4b`; the verified turn streamed visible assistant text, committed real usage accounting, and completed in about half a second in the development smoke;
- session persistence/migration catalog work, DeepSeek provider lifecycle work, plugin lifecycle work, workspace service behavior, and process-management foundations have been merged centrally;
- focused desktop development measurements currently show the native GPUI process starting about **4.8× faster** and using dramatically less memory than the original Electron development tree, but these are incomplete-development-build measurements rather than final product benchmarks;
- the full sidebar-files Rust test suite currently passes, including cancellation and subtree-cleanup lifecycle coverage;
- the first verify/fix remediation wave is merged centrally: localization/asset cleanup, bounded transcript row projection, settings-shell behavior, terminal styled rendering/scrollback ownership, ask-user tool error contracts, workspace row actions/remote search, and native stats/compaction surface fixes. Its integration validation included focused passing tests across ui-core, settings-general, terminal-controller, ask-user, and ui-prelude plus compile validation for the GPUI/chat/core crates;
- the first 38-lane backend remediation fleet is also merged centrally: it includes native service factories, session projection/publication work, system-prompt/persona composition, tool batching and cancellation repairs, persistence migration/runtime work, provider/catalog work, plugin lifecycle fixes, memory-budget hardening, and the first desktop connection/composition wiring. A later boot-composition fix centrally removed the prior Tokio runtime crash and missing native tool-executor factory, so the desktop backend now reaches `Ready`; remaining failures are endpoint composition and shell state rather than process startup;
- the 38-lane product/web verify-and-fix fleet is merged centrally as well, covering broad desktop/browser product-surface repairs across session/composer UI behavior, settings/controller integration, workspace/terminal surfaces, accessibility/localization end-to-end fixes, and web host composition;
- the first exact visual-parity integration is central: the oracle-derived browser first-run shell and native GPUI first-run geometry/sidebar/composer parity work are merged, with Rust/WASM dependency isolation validated;
- the next visual wave is also central: browser first-run continuation, oracle-derived Settings modal/theme/control improvements, and the first native right-sidebar panel alignment are merged. Fresh screenshot comparison shows real convergence — the Rust shell now has a right-side terminal panel/chip and a closer Settings modal — but it is still visibly incomplete rather than indistinguishable;
- focused validation for that visual wave passed: Rust formatting, native GPUI check, 32/32 native shell tests, native and wasm32 `dsh-client-web` checks, and the repository pre-push typecheck gates;
- current development memory measurements remain promising but unproven as a whole-product guarantee: about **111 MiB RSS** for `dsh-gpui` plus about **31 MiB** for the desktop host in the latest visual test.

Active shared-VM verification and remediation fleets are continuously checking and fixing parity rather than only inventorying gaps. The latest end-to-end runtime audit is deliberately blocking release claims: the backend now reaches `Starting → Ready` without the prior Tokio crash, but the shell still incorrectly remains red `Disconnected`; the first-run Preview Notice cannot persist its acknowledgement and blocks normal use; `terminal/shells` is not registered and returns 404; settings mutation/credential/provider endpoints are incomplete; browser prompt execution now has its first real working path: the Rust browser backend composes `SessionPersistenceRuntime`, `LiveAgentHost`, and the production AgentLoop/NVIDIA NIM adapter, and a real browser-visible prompt completed with assistant text and usage-bearing durable events. This is still an interim composition: it is text-only, uses the configured browser default model route, and does not yet expose the full production tool registry/provider catalog/settings mutation plane. The browser WebUI CSP/mount defects are fixed in the working tree: the shell stylesheet ships as an external CSP-compliant artifact, BrowserApp inline style attributes were replaced with classes/data attributes, and the Leptos app now mounts into the validated `#root` container instead of leaving an empty full-screen shell. The right sidebar still lacks the oracle's Start tab, Workspace files/New terminal/More tools cards, browser/tool panels, and working shell prompt. Those are active blocking defects, not accepted final behavior. Major unfinished areas include native backend endpoint composition, full browser production tool/provider composition, exact TypeScript-derived visual parity, full Settings/More/account/preset/plugin parity, full legacy JavaScript plugin compatibility, real-time multi-client synchronization, transcript/tool/workflow edge cases, packaging, final memory-budget proof, and end-to-end desktop/browser recordings.

Use the upstream [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) repository for the current supported product.

## Original project

DeepSeek Harness (`dsh`) is an open-source agent harness developed by [DeepSeek AI](https://deepseek.com), built on an everything-is-a-plugin architecture and powered by [Cordis](https://github.com/cordiverse/cordis). This repository preserves the original project license and attribution while experimenting with a native Rust implementation.

## License

[MIT](LICENSE)

Third-party dependencies and their licenses are disclosed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
