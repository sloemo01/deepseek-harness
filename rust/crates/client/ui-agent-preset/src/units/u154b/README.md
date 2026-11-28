# u154b — agent-preset roster state, locales, and plugin body

Native Rust port of `packages/client/ui-agent-preset/src/client/{index,seat-store,section-store,settings-store,locales,guide-locales}.ts`.
The GPUI views (`AgentPresetSeat`, `AgentPresetLabel`, `AgentPresetSection`, `CreatePluginMenuItem`, `PresetGuideDialog`) belong to unit `u154a`.

## Modules

| Module | Original | Contents |
| --- | --- | --- |
| `locales_data` / `locale` | `locales.ts`, `guide-locales.ts` | All 47 `settings.agentPreset` keys in en, zh, ja, es, fr, de, ru and pt, copied verbatim; `message()` falls back to en, then zh, like `Catalog`; `PresetCopy` stands in for `ctx.locale.bind`. |
| `display` | `dsh-agent-preset-registry/display` | `is_built_in_preset` and `preset_display_text`. |
| `types` | `dsh-agent-preset-registry/types` | Roster, document, option and `RemoteError` payloads with camelCase serde. |
| `store` | `dsh-client-store` | `SnapshotStore` (sync flush, `Rc` snapshot identity), `Observable`, completion helper. |
| `settings_store` | `settings-store.ts` | `AGENT_PRESET_SETTINGS_NS`, `write_default_preset`, `requires_coding_tools`, `read_roster` (maps `gateway/invocation-unavailable` to an empty roster), `preset_options`, `AgentPresetSettingsController`. |
| `seat_store` | `seat-store.ts` | Hero-chip stage/apply state machine: newest-load-wins, shared stage, single-flight selection, refusal identity, intro cue, `sync_blank_session`. |
| `section_store` | `section-store.ts` | Shared roster load, viewer request fencing, single-flight default write, Coding Tools correction (revision-fenced write to `standard`). |
| `u003_sessions` | `client/sessions/service.ts` adapter | `CatalogSessionsService` / `CatalogSessionBinding` implement the `SessionsService`/`SessionBinding` seam over the u003 catalog: generation-keyed stable `Rc` binding identity, retirement-driven LIFO cleanups derived from catalog invalidation plus scope disappearance. The module documents why the live `dsh-core-agent` `Agent` does not satisfy this seam (wrong tier: client generation retirement, not host agent disposal) and the exact residual ordering and loud-failure gaps. |
| `plugin` | `index.ts` | `AgentPresetPlugin::apply` and `dispose`, seats per Provider binding, Developer tools gate, coalesced reconcile loop, refresh on `settings/document-updated` and `connection/reset`, slot registrations, Creator draft, analytics. |
| `analytics` | `analytics.ts` (`u154a`) | Mirrors `analyticsMode` because the plugin body classifies picks. Merge it with u154a's copy when integrating. |
| `gpui_bind` | renderer `useStore` | `observe_store(store, cx)` calls `cx.notify()` when the store publishes. |

## Integration contract

All controllers use `Rc` and `RefCell` and must run on the GPUI foreground executor. The integrator provides:

- `AgentPresetsRemote` (`list`, `read`, `select`) and `SettingsRemote::update(ns, patch, expectedRevision)` over the Rust `api-remotes` client. A transport failure is returned as `Err(RemoteError)` with the transport message.
- `SessionsService` is now implemented by `u003_sessions::CatalogSessionsService` over the narrow `SessionCatalog` seam. The integrator implements `SessionCatalog` over u003 `ClientSessions` (verbatim forwards) and pumps catalog invalidations onto the foreground executor — the one wiring step this crate cannot own, because u003 listeners are `Send` and foreground `Rc` closures are not.
- `RemoteEvents`, `LocaleRegistry` (register `locale::MESSAGES` under `settings.agentPreset`; the shared `Catalog` has no runtime namespace registration yet), `Observable` sources for the `ui-settings` Coding Tools value, the `agent-preset-registry` form gate and `configForms.developerTools.enabled`, the optional `ProductAnalytics`, and a `LocalSpawner` (for example `cx.spawn(...).detach()`).
- A `SlotRegistry` that maps each `AgentPresetSurface` to its u154a view. `register` mounts immediately. `inject` mounts each time the slot is declared, including declarations that arrive after `apply`.
- Call `mount_conversation_scope` when the `conversation` and `uiWorkspace` scope becomes available, and run its disposer when the scope goes away.

Metadata: `slots::*` (names, ids and orders: header label -10, settings section 20), `INJECT`, and `CONVERSATION_SCOPE_INJECT`.
