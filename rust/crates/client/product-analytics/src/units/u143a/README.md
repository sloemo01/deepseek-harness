# Desktop analytics policy

Only a native desktop client starts the authenticated policy stream. Invalidate on carrier failure and disposal and use a fresh subscription for the next carrier. Disabled events are dropped, not retained for reconnect. The Host rechecks current permission immediately before emission after the metadata fetch.

`ProductEvent` is the approved RPC envelope. Pass platform metadata through `Environment::project`, and call `HostPolicy::accept` before starting environment or identity work and `HostPolicy::emit` after both settle. The adapter owns the policy stream, bounded OS queries and their app-lifetime cache, fresh device identity, and the telemetry sink. This crate does not start OS commands or network connections.
