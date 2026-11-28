# Rust migration workflow plan

The migration is organized as exactly 200 agents:

| Stage | Agents | Purpose |
|---|---:|---|
| Architecture mapping | 11 | Extract exact contracts and behavioral invariants by domain. |
| Implementation | 169 | Rewrite assigned production source files into owned Rust unit directories. |
| Domain integration | 5 | Merge implementation branches by domain and wire crate-local module graphs. |
| Final assembly | 1 | Assemble domain branches into the integration branch. |
| Compile fixing | 10 | Resolve cross-crate type/API/build failures in parallel by domain. |
| Validation | 4 | Check backend parity, persistence/protocol parity, GPUI visual parity, and launch/packaging behavior. |

## Architecture domains

1. Plugin system: Cordis, boot, bundles, presets, extension composition.
2. Core runtime: sessions, events, agent loop, compaction, context, storage.
3. Model layer: LLM providers, streaming, Typert generation/runtime.
4. Tools and execution: filesystem, shell, subprocesses, sandbox, terminal, SSH, LSP, web, computer/browser use, MCP, PTC.
5. API and host: remotes, gateway, controllers, authentication, SDK, ACP, interaction, credentials, account.
6. UI foundation: connection, store, locale, theme, primitives, layout, renderer, shortcuts.
7. Conversation UI: chat, conversation, sessions, renderer, approvals, feedback, user questions.
8. Workspace UI: workspace, files, terminal, browser, document preview, deliverables, file actions.
9. Settings and operations UI: settings, plugins, agent teams/presets, workflows, jobs, schedules, skills.
10. Applications and shell: CLI, desktop shell behavior, web compatibility surface, Python runtime, packaging.
11. Experimental and support: experimental capabilities plus test-support and utility packages, mapped back to the production surfaces they exercise.

## Implementation ownership

`manifest.json` is generated from production source files in `packages`, `apps`, `vendor`, and `python`, excluding tests and build outputs. It balances 465 atomic package/file chunks into 169 implementation units. Every unit owns disjoint `src/units/uNNN/` directories inside target crates, so branches can merge without overlapping file ownership.

## Parity rules

- Preserve all externally visible behavior, including wire protocols, persistence formats, configuration names and semantics, session event ordering, tool behavior, error behavior, keyboard shortcuts, localization, and UI copy.
- The GPUI UI must be native Rust. Browser/WebView embedding is a compatibility failure.
- Pixel parity means matching geometry, spacing, typography, color, focus/hover/active states, scrolling, overflow, truncation, icons, animations, and platform window behavior.
- Backend parity includes the same Remote RPC and stream contracts, authentication admission behavior, session persistence, plugin lifecycle semantics, and real model streaming behavior.
- TypeScript tests are oracle evidence. Porting every test is not required before implementation, but behavior must be validated against the existing implementation through recorded sessions, protocol fixtures, and side-by-side UI comparison.
