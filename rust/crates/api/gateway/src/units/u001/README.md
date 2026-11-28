# Migration unit u001: API gateway

This unit ports `packages/api/gateway` to native Rust. The implementation is intentionally transport-native rather than a TypeScript transliteration, but preserves the public wire and lifecycle contracts of the TypeScript package.

## Implemented behavior

- Exact `/api/remote.mux` logical-stream frames, strict object-key validation, omitted-versus-null `value` handling, `$events` ready/emit/waterfall/cancel frames, and `$events/result` envelopes.
- Unary/stream endpoint validation, exact named arguments, strict/SRC codec facades, lookup and Context provider mismatch detection, access-decision ordering before lookup resolution, resource readers/defaults, withdrawn-definition denial, and stable `gateway/*` / `remote-access/denied` failure projection.
- Host stream mux behavior: duplicate stream-id close, unknown-stream frame dropping, bounded uplink byte accounting, item-after-end and overflow violations, production-order downlink writes, connection backlog pressure, logical cancellation, peer-disposal close (`1001`, `peer left`), binary/protocol close (`1003`/`1008`), missed-heartbeat termination, and cleanup of finished stream ids.
- Client stream mux behavior: ordered open/item/end/cancel frames, uplink queueing before open, top-level undefined uplink items, terminal failure isolation, physical carrier-loss classification, stream disposal, and reconnect supervision.
- Client reconnecting stream, snapshot stream, and journal stream supervisors, including generation acceptance, cursor continuity, gap repair, notification holdback during repair, duplicate removal, and protocol violation failures.
- Forwarded Host events on both sides: one event source, ready generation facts, owner-only waterfall answers, first-result settlement, `next` delegation, cancellation frames, access-filtered broadcasts, event-result correlation, and pending-event introspection.
- Invocation uplinks decode through generated strict codecs when declared, fail the whole logical stream with `gateway/input-invalid` at field `uplink`, close with the downlink, and expose carrier byte windows.
- JSON object insertion order is preserved through the crate-local `serde_json/preserve_order` feature union.

## Integration contracts owned by other units

The TypeScript package sits inside Cordis and generated Typert reflection. Those owners do not exist in this crate, so this unit exposes narrow Rust facades rather than inventing different behavior:

- `LookupProvider` and `ContextProvider` in `gateway.rs` must be backed by the Typert registry migration unit. Provider `wire` and `wire_type_symbol` values must come from generated descriptors; Gateway performs mismatch checks here.
- `RemoteMethodHandler` in `gateway.rs` is the native service-method boundary. A Cordis integration unit must register only live service implementations, perform service/binding availability checks, and withdraw registrations with their fibers.
- `RemoteAccessService` is supplied by the API remote-access migration unit. Absence is fail-closed for non-owner calls.
- HTTP admission, authentication, unary envelope emission, multipart attachment framing, and the WebSocket upgrade are supplied by the connection/webserver migration units. `TypertGatewayRuntime` returns the pre-envelope unary result; it does not own HTTP response framing.
- `MuxSocketFactory` and `ClientUnaryRpc` are supplied by the native connection owner, which also owns cookies/authentication, TLS policy, backoff scheduling, and connection-generation state.
- Cordis object identity for forwarded-event `agent` fields is represented by explicit native agent/peer identities and `project_remote_event_request`'s `agent_is_subject` argument. The runtime that owns native agent objects must perform that identity check before projection.
- `PeerScope::signal` is the peer-disposal effect boundary. The authentication/connection owner must cancel it exactly when the Cordis Peer scope is disposed.

## Deliberate native representations

Rust has no JavaScript `undefined`, object identity, `Error` prototype chain, or `AbortSignal`. This unit uses these explicit representations:

- `Option<Value>` at a top-level stream/uplink/result position: `None` means absent/`undefined`; `Some(Value::Null)` means JSON null.
- `CancelToken` for monotonic cancellation lifetimes.
- `RemoteFailure` for the stable wire-safe part of `RemoteError`; cause identity/prototype chains are process-local and are not wire data.
- `ResourceArgument::Cancellation` for the cancellation position passed to resource readers.

## Asset and locale inventory

The package inventory contains only documentation metadata (`locale/*.json` with the plugin title `api-gateway`) and bilingual package README files. There are no runtime UI strings, icons, fonts, themes, images, or client CSS in this unit. No user-visible copy beyond stable error and close reasons is localized by the TypeScript source.

## Known parity limits inside this unit

- `tokio-tungstenite` 0.27 does not implement `permessage-deflate`. The options and compression contract are represented, but actual compression negotiation/frame compression must be supplied by the webserver socket integration or a replacement websocket carrier.
- Binary result attachment extraction/multipart framing is not representable in the current `serde_json::Value` method-return facade. The HTTP connection unit must compose attachment metadata/bytes with this unit; a future native `RemoteValue` facade is needed for byte-bearing business values without changing wire behavior.
- serde_json cannot preserve JavaScript's distinction between integer `-0` and `0` after parsing. Floating `-0.0` remains observable, but integer negative-zero rejection requires a custom JSON parser.
- JavaScript object/prototype identity, accessors, non-enumerable properties, cause chains, and plain-object prototype checks have no exact meaning for native Rust values. The public wire is JSON, so these affect only same-process edge behavior and are documented at the relevant facades.
