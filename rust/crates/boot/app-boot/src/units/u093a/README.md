# Native profile integration

The launcher builds an environment snapshot and calls `compose_profile`. It passes the resulting composition and the process-owned providers to `boot_with`. The providers mount before configured rows and stay available until those rows finish shutting down. The launcher owns the resulting Cordis runtime and calls `Runtime::shutdown` on exit.

Supply native factories in `Registry` before boot. Use `LegacyResolver` to admit legacy packages and provide their import location. The supplied `JsBridge` owns expression evaluation and legacy plugin activation. Native factories take precedence when a name is registered in both paths.

`register_presets` installs the native factories for the preset registry, declarations, and persona. The agent runtime implements `PresetMounter` and `MountedPreset`. A mount owns a scoped Loader revision. Its agent binding attaches the revision as the parent of that agent's scope and registers removal on the agent context. The preset registry keeps retired revisions until the last bound agent releases them.

The prompt service publishes `PromptService` under `systemPrompt`. Its adapter resolves the named section orders and owns the registration effects in the supplied context. It renders section text through the system prompt registry's existing template evaluation path.

When booting a command-line app, supply `dsh_boot_cmdline::units::u100a::Launcher` as a process-owned provider. A stdio protocol owns reading stdin and passes its EOF notification to `exit_on_stdin_end`. Settle `AppReady` after startup commits or fails so EOF during activation can preserve the startup outcome.
