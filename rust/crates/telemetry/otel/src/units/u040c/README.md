# Migration unit `u040c` — `packages/telemetry/otel`

Rust port of the independent ordinary-event and Session-log OTLP/JSON channels.

## Module map

| TypeScript source | Rust module |
| --- | --- |
| `src/transport.ts` | `transport.rs` (shared resolution, `resolve_transport`) |
| `src/event-transport.ts` | `transport.rs` (`OtlpLogExporter`: retry loop, gzip, cancellation, 4 MiB response ceiling) |
| `src/session-log.ts` | `session_log.rs` |
| `src/event-log.ts` | `event_log.rs` |
| `src/index.ts` | `service.rs` |
| `@opentelemetry/otlp-transformer` `JsonLogsSerializer` | `otlp_json.rs` |

## Behavioral notes for integrators

- Both reporters spawn one actor task on the Tokio runtime at construction; construct them
  inside a runtime. Reporting/emitting is synchronous and non-blocking, matching the
  JavaScript `onEmit` path.
- `SessionId` and the `SessionLogRecord.event` JSON envelope are narrow cross-lane facades:
  the session-format unit owns the canonical branded id and `SessionEvent` type. Convert at
  the channel boundary. `content` is `serde_json::to_string` of the supplied envelope; key
  order follows the supplied `serde_json::Value` (the canonical event serialization order is
  owned by the session unit, as in TypeScript where `JSON.stringify` preserves the capture
  policy's object shape).
- Retry behavior merges the two JavaScript layers (SDK network delegate + `got` on the event
  channel), which share the same retryable status set: 429/502/503/504, up to 5 retries,
  `Retry-After` (delay-seconds form) honored, exponential backoff `2^n * 1000 ms` plus up to
  100 ms noise capped at 5000 ms, all bounded by the per-export deadline.
- Environment resolution follows `getSharedConfigurationFromEnvironment('LOGS')` for timeout
  and compression only. `OTEL_EXPORTER_OTLP_HEADERS` is deliberately not inherited, matching
  `logTransportOptions`.
- Owned-value serialization in Rust cannot fail the way JavaScript object serialization can,
  so the TypeScript "serialization failed; record rejected" path has no reachable counterpart;
  byte-measurement rejection and queue-full rejection are preserved exactly.
- `shutdown_with_deadline` on the event channel cancels in-flight requests and retry waits
  when the deadline token fires; still-queued batches then fail fast at export entry, matching
  the abort-discards-pending outcome of the TypeScript original.
