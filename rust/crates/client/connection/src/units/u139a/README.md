# Native Connection protocol

The shell carrier sends `UnaryCall::body` as JSON to its validated route on the selected Host. It supplies admitted credentials, HTTP status handling, cancellation, and decoded multipart fields. Endpoints receive the JSON value plus typed byte replacements, preserving null versus omission.

Use one `Mux` per authenticated WebSocket at `/api/remote.mux`. The carrier serializes uplinks, dispatches matching downlinks, and terminates pending consumers reported by `disconnect` on carrier loss. The mux generates IDs and isolates logical stream lifetimes. Authentication, Socket I/O, readiness, and reconnection are caller responsibilities; the protocol types themselves perform no network I/O.
