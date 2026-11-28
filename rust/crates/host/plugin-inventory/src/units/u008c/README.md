# Migration unit u008c — plugin inventory

Native Rust implementation of the plugin-inventory wire vocabulary and pure
projection: exact fiber-state mapping including `DISPOSED -> null`, non-group
filtering, failure diagnostics, preset composition shapes, conditional
enablement, and management availability. The Cordis Loader owner supplies
`LoaderEntryProjection` values; the Remote gateway layer can expose
`project_plugin_inventory` without adding a cache.
