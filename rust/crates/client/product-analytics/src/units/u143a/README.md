# Desktop analytics policy

Only a native desktop client starts the authenticated policy stream. Invalidate on carrier failure and disposal and use a fresh subscription for the next carrier. Disabled events are dropped, not retained for reconnect. The Host rechecks current permission immediately before emission after the metadata fetch.

The adapter must supply a typed, approved metadata event and own the stream, environment queries, identity, and telemetry sink. This crate does not collect data or start a network connection.
