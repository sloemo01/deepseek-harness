# Native plugin-market Discover tab (u157a)

## Summary

This unit ports the plugin-market Discover tab oracle
(`packages/client/ui-plugin-market/src/client/`): the `DiscoverController`
snapshot-store reads and source edits, the pure presentation helpers, the
eight-language copy tables, Git index-source syntax, and the GPUI rendering
of the browser, entry detail, sources dialog, and install/update confirm
dialog. It does not contact npm, git, or the Host itself: every read crosses
an injected facade.

## Assembly

1. `pub mod u157a` is already declared in the crate's generated
   `src/units/mod.rs`.
2. Build one `DiscoverController` per Discover registration. It is `Rc`-bound
   and single-threaded like the oracle store. Construction needs:
   - a `PluginMarketRemote` implementation — the cross-lane facade standing
     in for the oracle's `remote.pluginMarket` Host API
     (`listIndexes`/`search`/`setIndexes`/`readEntryDetail`, see the trait
     docs in `store.rs`);
   - a `RegistryProbe` implementation — the facade for
     `pluginRegistryProbe.fastest`, used only to order npm file downloads
     npmmirror-first when that registry answers fastest;
   - a base-URL closure equivalent to the oracle's `base()`, used to resolve
     relative detail-document images against `api/plugin-market/detail-file`;
   - a `Spawn` executor seat for detached reads (in GPUI assembly, spawn on
     the window's foreground executor);
   - a `notify` callback republishing state to observers (the oracle's
     snapshot-store subscription fan-out).
3. Build one `DiscoverView` entity per tab with `LocaleSeams`:
   - `language` — the oracle's `useLanguage()`;
   - `resolve_text` — `LocalizedText` resolution, normally the unit's own
     `LocalizedText::resolve`;
   - `format_date` — the oracle's `Intl.DateTimeFormat` seat
     (`presentation.formatDate`); there is no ICU date formatter in the Rust
     workspace, so the host assembly must inject one;
   - `compare` — the oracle's `Intl.Collator` seat used to order categories,
     labels, and sort keys by their localized titles;
   - `reduced_motion` — the oracle's `prefers-reduced-motion` media query,
     which disables the skeleton pulse animation.
4. Install/update/open-installed gestures are `PageActions` seats owned by
   the plugin-manager page assembly (the oracle routes them through the
   Plugins page); the confirm dialog only asks the user before delegating.
5. Call `controller.ensure()` when the tab becomes visible, wire
   `controller.sources_changed()` to Host index-configuration change events
   and `controller.bundles_changed()` to install-set change events, and call
   `controller.dispose()` on teardown.

## Wire and behavior contracts

- `MarketCompatibility` serializes `compatible` as the bare boolean of the
  oracle wire format; the exemption flag and runtime requirements ride along
  only for incompatible rows.
- `detail_key` is byte-exact with the oracle: a JSON pair of language and a
  `{url,name,version,npm}` object with fixed key order.
- Listing reads pin `fetchedAt` of the first page across paging and restart
  once when the document changes mid-read; a second change fails the read
  with `plugin-market/changed`.
- Detail reads are keyed per language, dropped when superseded, and never
  reordered across a `details_reset`.
- Git index sources reject credentials, fragments, unknown query keys,
  repeated `path`/`ref`, `..` segments, and invalid ref names exactly as
  `util/plugin-market-index`'s `source.ts` does; canonical URLs carry the
  options as `path`/`ref` query pairs and never in the clone URL.

## Known gaps and injected seats

- `Intl.Collator` and `Intl.DateTimeFormat` have no workspace equivalent;
  both are `LocaleSeams` injections. Tests drive them with ASCII collation.
- Markdown rendering covers headings, paragraphs, emphasis, links, code
  blocks, lists, and quotes through `pulldown-cmark`; raw HTML inside
  documents is not rendered (the oracle sanitizes then renders it). The
  detail-document copy buttons and footnote navigation of the oracle's
  shared `DetailDocument` primitive belong to the host assembly's markdown
  layer.
- Icon frames rely on `gpui::img`'s `with_fallback` for load failure; the
  per-icon failure ledger the oracle keeps in local state has no GPUI-side
  need because the fallback is declarative.
- The draft/path/ref text inputs support append and backspace editing plus
  full replacement, not arbitrary caret positioning; they are integration
  input seats for the host assembly's text-input primitive.
