# LSP stdio composition

Use `StdioProvider` with an interactive subprocess provider and a filesystem `Host`. The host resolves provider-native workspace/file URIs, checks canonical containment, and performs the bounded document read. The subprocess adapter provides lossless pipes and owns process-range termination and reaping; it need not run on the same host as the harness. Keep the provider registration for the lifetime of that configuration and call `dispose` during teardown to await managed-range quiescence. Queries for one workspace serialize their transient document lifecycles; different workspaces can run concurrently.

This crate does not supply the local/SSH interactive spawn adapter or register itself in a product profile.
