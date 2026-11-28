# MCP connector accounts

Supply a manager adapter that lists managed servers, publishes status changes, starts authorization, cancels the exact attempt, signs out, or restarts. `ServerAccount` projects the manager's credential-free server and OAuth views into the connector-account operation model, retains the latest finished sign-out or restart until the next authorization starts, and notifies observers only for its own server.

`present` reproduces the Plugins page display decisions and shared localized copy; connector registrations supply the service-specific text. `McpAccounts` prepares the `mcp:<server>` registration, operation notices, section copy, and presentation closure for the Host connector-account registry. The account layer does not acquire, store, or read OAuth secrets.

## Known limitations

The Cordis service lifecycle and the concrete `mcpManager`/`connectorAccounts` adapters are integration hooks owned outside this unit. `LocalizedText` is mirrored locally until integration can share the package-manifest crate without changing this lane's locked dependency graph.
