# Migration unit u004c — SDK protocol

Native Rust implementation of `packages/sdk/protocol`.

Implemented: newline-delimited JSON-RPC 2.0 frame classification, malformed-line
drop behavior, normalized object params, `-32601`/`-32603` server failures,
pending response correlation, error-frame code/message/data preservation,
request cancellation by abandonment, close/input-end permanent failure, and the
named Harness SDK initialize/session/approval/user-question/subagent wire
shapes. Merge-extensible content/session/command payloads remain lossless JSON.

Cross-unit contract: process stdio or SDK child-process owners supply the async
byte streams. Session event schemas are owned by the Session lane and are not
revalidated here, matching the wire-protocol boundary.
