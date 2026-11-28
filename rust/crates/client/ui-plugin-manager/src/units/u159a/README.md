# Unit u159a — plugin manager locale dictionaries

Native Rust port of `packages/client/ui-plugin-manager/src/client/locales.ts`.

- `keys.rs`, `dictionaries.rs`: generated, verbatim copy of the `zh` (key source of truth), `en`, `ja`, `es`, `fr`, `de`, `ru`, `pt` dictionaries plus `INSTALL_GIT_EXAMPLE` / `INSTALL_PATH_EXAMPLE`. Every dictionary carries all 297 keys, so `[&str; KEY_COUNT]` tables are indexed by `PluginManagerLocaleKey as usize`.
- `mod.rs`: `NS = "pluginManager"`, `PluginManagerCopy` (the `ctx.locale.bind(NS)` translate function), `interpolate` (one-pass `/\{(\w+)\}/g` replacement; missing params stay verbatim), `fallback_chain` (every language → `en`), `messages()` rows in the `(namespace, language, key, message)` shape of `dsh_ui_prelude::generated::locales::MESSAGES`, and the `PluginManagerLocalize` trait on `gpui::App`.

## Regenerating

Copy `locales.ts` beside the generator used for this port (Node ≥ 24 type stripping: `import * as L from './locales.ts'`) and emit `keys.rs` / `dictionaries.rs`; string literals are `JSON.stringify` output with `\uXXXX` rewritten to `\u{XXXX}`.

## Integration contract

- `src/units/mod.rs` is generated and owned elsewhere; integration must add `pub mod u159a;` there.
- `dsh_ui_prelude::locale::Catalog` builds its table only from its generated `MESSAGES` and exposes no registration API. Until it accepts runtime namespaces, consumers use `PluginManagerCopy` / `PluginManagerLocalize` directly (they read only `Catalog::locale()`); an integrated catalog can ingest `messages()` instead.
- Untyped `t_key` lookups consult `common` through `CommonLookup`; the `Catalog` impl uses `Catalog::lookup`, whose chain is `[active, en, zh]` rather than the Web client's `[active, en]` — identical for the shipped `common` tables, which carry every key in `en`.
