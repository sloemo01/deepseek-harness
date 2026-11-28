# Backend parity fixture harness

The [Rust fixture corpus](../validation/fixtures/backend.v1.json) defines seven checks against the TypeScript backend. Each case names its source file and test or recorded scenario. The fixture checks do not require a model key, network service, UI, or implemented Rust product unit.

## Coverage

| Fixture | What it checks |
| --- | --- |
| `simple-turn-order` | Exact published turn and step boundary order, first durable inbox receipt, last durable turn boundary, and projected message roles, assistant text, and usage. |
| `jsonl-assistant-roundtrip` | Restored event objects equal the written events, including sequence, timestamps, message identity, and compact Assistant stream records. The source test's title mentions bytes, but its assertion compares event objects, not serialized bytes. The fixture replaces the generated message UUID with a fixed one. |
| `cancel-mid-stream` | User cancellation while the provider is waiting ends the turn as aborted and emits a committed Assistant message end whose index equals the chunk count. |
| `cancellation-wins-over-retry` | Cancellation from the request-error handler takes precedence over its retry action: one request, one turn, and an aborted reason. |
| `live-and-durable-stream` | Start/chunk/end framing, dense revisions and chunk indices, ordered deltas, exact live/durable chunk agreement, no standalone durable chunk events, and an end that references an already committed Assistant message. |
| `normalized-model-error` | An exhausted provider script yields one live `LlmError` with the normalized failure payload and closes both the published and durable turn as an error. |
| `v4-empty-response-retry` | The recorded V4 header version, durable event order, retry failure and ordinal, correlation between retry and retry-started, and successful turn completion. This is a restore check, not a rerun of the recording. |

## Run and connect

From `rust/`:

```sh
cargo fmt -p dsh-backend-parity --check
cargo check -p dsh-backend-parity --all-targets --locked
cargo test -p dsh-backend-parity --locked -- --nocapture
```

`Corpus::load` validates the fixture schema and invariants. The tests also check source references, compare the retry projection with the committed JSONL, and exercise deliberate observation and persistence mismatches.

Implement `BackendAdapter::replay` in a test owned by the Rust backend. It receives the case ID, source, scripted input, and requested probes, but no expected values. Return observations captured from the backend, including the whole restored event array for `RestoreExactEvents`. For the recorded case, load the source JSONL through the implementation and report the requested projection from the restored events; the fixture test that reads the source directly is only an oracle check. Let `Case::check` compare observations exactly and treat missing probes, mismatches, or adapter errors as failures.

For agent cases, the mock `Text` reply follows the TypeScript `textResponse` helper: block start, one delta per character, block end, usage, and stop. `HangAfterPartialText` emits the text block start and `partial` delta before waiting for cancellation. Trigger `CancelWhileStreamHangs` when the provider is waiting, not after a fixed delay. `CancelThenReturnRetry` requests user cancellation inside the request-error callback before it returns retry. Use provider `mock` and model `mock` for the agent fixtures. Count state changes and compare IDs, payloads, and indices from observed publications and persisted records rather than treating correlated probes as fixture constants.

## Gaps

- No native Rust adapter is registered in this crate. All seven cases are pending for the product; passing fixture tests do not establish Rust backend parity.
- The fixtures do not cover complete event payloads, full Session header and file-byte parity, torn tails, SQLite, V0–V3 upgrade and refusal cases, fork and resume, or compaction.
- Agent coverage does not extend to real provider protocols, tool execution, shutdown/drain, interrupted tool batches, full retry policy, or crossed attempts under concurrent workloads.
- RPC/SDK projections, plugin loading and disposal, the JS compatibility bridge, and GPUI behavior are outside this harness.

See the [backend behavior audit](backend-behavior-audit.md) and [protocol and persistence audit](protocol-persistence-audit.md) for the wider contracts.
