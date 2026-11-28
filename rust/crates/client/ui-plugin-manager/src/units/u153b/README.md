# Native plugin-manager state (u153b)

## Summary

This unit owns the Plugins page's shared state, navigation, notice copy and
install analytics classification. `PluginManagerModel` exposes them as one
registration-owned GPUI entity. The reducer does not run shell commands, make
network requests, change profiles or render a replacement Plugins page.

## Assembly

1. Register `units::u153b` in the crate's generated `src/units/mod.rs`. It
   currently exposes the older unsplit `u153` placeholder. This unit cannot
   modify the generated file.
2. Create one `PluginManagerModel` per Plugins registration. Seed the last
   choice from `REGISTRY_MEMORY_KEY` (`dsh.plugin-manager.install-registry`):
   null means no prior choice; an offered choice may contain a null registry
   (pnpm's own configuration); custom choices carry a URL. Persist
   `RememberRegistry` effects, preserving these distinctions. A Discover
   override applies only to its dialog and must not be persisted.
3. Supply UUID-v4 request IDs and platform-default locale collation (the
   oracle calls `String.localeCompare` without a language argument). Supply
   one millisecond clock to gestures and completions for version timestamps,
   refresh timing and analytics durations.
4. Execute returned effects on the owning registration's UI/async tasks and
   feed typed replies through `receive` on the entity. Route initial Remote
   access, reconnect and Host changes through `host_changed`. This invalidates
   sibling detail documents but does not read inventory before first use.
   Dispose the model, release subscriptions, and abort its inspection on
   registration teardown. Do not tie the install or its log subscription to
   dialog visibility.

## Host and sibling contracts

| Effect | Oracle endpoint or owner |
| --- | --- |
| `ReadInventory` | `pluginInventory.list`: compare `managementAvailable` with true |
| `ReadPackages` | `pluginManager.listBundles` and `listPlugins` concurrently |
| `ReadRegistries`, `ProbeFastest` | `pluginManager.registries`, `pluginRegistryProbe.fastest` |
| `Inspect`, `AbortInspect` | `pluginManager.inspect(spec, {registry}, signal)`; cancel by local ticket |
| `Install` | `pluginManager.installBundle(spec, {enabled, requestId, registry, saveExact?, approvedBuilds?})` |
| `WaitForInstall`, `CancelInstall` | `pluginManager.waitForInstall(requestId)`, `cancelInstall(requestId)`; only the Host confirms cancellation or reports absence |
| `SetEnabled`, `SetRowEnabled`, `Remove` | `pluginManager.setBundleEnabled`, `setPluginEnabled`, `removeBundle` |
| `ListVersions`, `Update` | `pluginManager.listVersions(package, {})`, `updateBundle(package, version, {registry, requestId})` or `{spec, requestId}` |
| `WaitRefresh` | GPUI timer, carrying its local ticket back in `RefreshTimer` |
| `InvalidateDetails`, `DisposeDetails` | u153a's detail controller reset and disposal; u153a also owns detail/file API, configuration ledger, client-sync, Settings links and the panel registration |

Preserve Host string discriminators, arrival order and the transport/operation
failure distinction when adapting payloads. In particular, `registry: null`
is explicit in inspect/install/update options. An absent log exit code is
still running, while an explicit null means no exit status. Map
`plugin-manager/install-state`, `plugin-manager/install-log` and
`plugin-manager/update-state` onto their matching events; ignore local ticket
numbers at the wire boundary. Use the Host package manager to apply profile
changes and handle pnpm/legacy plugins, not a client-side shell.

The optional analytics adapter maps `AddClick`, `InstallClick`,
`InstallResult`, `ConfirmUninstall` and `Toggle` respectively to
`plugin_add_button_click`, `plugin_install_click`,
`install_plugin_result`, `confirm_uninstall_plugin` and `plugin_toggle`.
Map `row` to the `plugin`/`bundle` value of `plugin_type` on toggles.
Use the service's live consent flag. Only send the classified `input_value`
from the analytics effect, not the Host install spec.

The eight static dictionaries come from `src/client/locales.ts`, not the
package's metadata-only `locale/*.json`. The renderer supplies locale
resolution for package metadata, including its configured fallback chain.
Pass the active locale through the page's translation seat for notice text.
Bundle and row metadata retains the artwork data URL unchanged; the renderer
uses `DshAssets` for shared glyphs and fonts and its color-preserving image
path for supplied artwork.

## Assembly gaps

- The native Host/transport adapter and generated module registration are
  external to this unit. Until integrated, the entity and its local tests are
  not reachable via the owning crate's default build graph.
- The Plugins page/More routes and renderer still need the sibling
  registration, slot/configuration forms (u153a/u153c) and the page's layout
  owner. The latter owns fuzzy/substring row filtering, scroll/highlight,
  artwork and previews, install-dialog focus/IME/Escape and visual states.
  No assembled native UI or pixel/keyboard comparison is provided here.
