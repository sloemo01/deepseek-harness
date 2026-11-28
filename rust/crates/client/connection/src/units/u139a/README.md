# Native Connection protocol

The shell carrier sends `UnaryCall::body` as JSON to its validated route on the selected Host. It supplies admitted credentials, HTTP status handling, cancellation, and decoded multipart fields. Endpoints receive the JSON value plus typed byte replacements, preserving null versus omission.

Use one `Mux` per authenticated WebSocket at `/api/remote.mux`. The carrier serializes uplinks, dispatches matching downlinks, and terminates pending consumers reported by `disconnect` on carrier loss. The mux generates IDs and isolates logical stream lifetimes. Authentication and socket I/O remain caller responsibilities.

The clock-driven `recovery::Controller` emits carrier actions and deduplicated connection states. The driver schedules `deadline`, supplies a uniformly distributed jitter fraction for retries, and reports `ready` after incremental delivery is attached. Report `ended` only after the generation and all its delivery are quiescent; a canceled generation is never replaced before then.
