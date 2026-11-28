# Native HMR integration

English | [中文](README.zh.md)

Mount `HmrPlugin` after the launcher provides `appReady`. Set watch roots and the polling interval in the application’s profile configuration. Profile, home, and command-line patches use exact paths, including paths whose parent directories do not exist at launch.

Implement `Runtime` in the Loader owner. Supply canonical file paths and the active module dependency graph from the legacy bridge. Mark modules linked by the process entry point as host-owned. Resolve each active plugin to its managed Loader entry, or mark the module unmanaged. Keep module loading, cache eviction, and generation publication in the runtime owner. For a native-only runtime return an available, empty graph.

Run profile mutations through `Hmr::run_exclusive`. In the same future, call `reconcile_in_transaction` to compare loaded modules and recompose the runtime. Automatic configuration and module updates use this queue. Reconciliation may unload HMR itself. Disposal then stops future work and allows the active transaction to finish.

Use `watch_config` for additional exact paths. Register the returned watcher's `close` with the owning plugin's disposal so callbacks finish before the owner releases their dependencies.
