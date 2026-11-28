# Legacy script realm registry

The plugin loader owns admission and script identities; a realm accepts its already-admitted script handle, not an arbitrary URL. Register a provider for its effect lifetime. After lookup, the caller owns and disposes the created instance. Removing a registration prevents new creation but does not revoke existing instances.

An engine adapter owns binding identity, cancellation during initialization and execution, and cleanup. Use the Cordis `JsBridge` for compatibility execution that its Node worker supports. This crate does not start an engine or provide JavaScript to the product UI.
