# Migration unit u010b: API remotes

This unit ports the runtime behavior of `packages/api/remotes`:

- the exact 31-entry forwarded-Host-event allowlist, including emit/waterfall modes and the five session resource readers;
- the pull-driven event queue that bridges synchronous Host listeners into the Gateway's asynchronous event source;
- scoped waterfall forwarding, including scope-carrier detection, direct Agent identity validation, reverse delegation through `next`, Client result settlement, rejection propagation, cancellation cleanup, and listener removal;
- the Host plugin registration body using the host home in each event-stream generation's ready facts;
- the Client assembly's exact 34 generated contribution selection, mount order, reverse-order rollback after mount failure, and reverse-order final disposal;
- the eight static plugin-metadata locale assets, copied verbatim in `locale.rs`.

The TypeScript module also consists largely of type-only re-exports. Those types are owned by their business crates in Rust and are not duplicated here; this crate exposes the runtime assembly seam those crates plug into.

## Cross-lane facades

The TypeScript oracle uses Cordis primitives that are not yet complete as native Rust packages. This unit isolates them behind narrow facades rather than inventing a second event or Remote system:

- `HostEventRegistry` is the portion of `ctx.on` needed here: positional JSON emit listeners and owned waterfall listeners. The core/event migration lane must implement it with real Cordis listener ordering and scope lifetime.
- `AgentHandle` is the live-Agent identity/lifetime projection. `AgentHandle::same_agent` is the JavaScript object-identity check; `context_released` must be cancelled exactly when the Agent Context is disposed.
- `WaterfallNext` is the one-shot Cordis waterfall continuation. Dropping it short-circuits the chain, as in Cordis.
- `ForwardedEventGateway` is the `ctx.typertGateway.registerRemoteEvents` operation. It is implemented for the Gateway unit's `RemoteEventBroker` and `TypertGatewayRuntime`.
- `RemoteContribution` and `ClientRemoteMount` are the generated contribution and `ctx.remote.$mount` seats. Owner lanes provide one contribution implementation keyed by the exact TypeScript `<package>/remote` module specifier listed in `CLIENT_REMOTE_SELECTION`.

## Native representations

- JSON data is `serde_json::Value` with insertion-order preservation enabled. Rust's typed boundary already excludes most non-JSON host values; the adapter still performs the oracle's runtime negative-zero recursion before enqueueing ordinary events or forwarding waterfall fields, so wire object order and JSON round-trip behavior remain stable.
- JavaScript `undefined` in a waterfall result is `None`; JSON `null` is `Some(Value::Null)`.
- The Gateway unit currently uses `CancelToken` and structured `RemoteEventRejection` for cancellation/failure values. Its reason strings do not preserve a JavaScript `DOMException` object identity or prototype; the stable name/message fields are preserved.
- Request fields are passed as an owned JSON object with the reserved live `agent` and `signal` values separated. JavaScript-only property details (symbols, accessors, non-enumerable properties and object prototypes) have no native meaning and therefore no wire behavior.
- `tsdown.config.ts` is bundling configuration only and has no Rust runtime equivalent.

## Validation

`cargo test -p dsh-api-remotes` covers allowlist order, session resource readers, listener attachment/cleanup, waterfall result resumption, direct-agent validation, uncarried-scope delegation, exact Client mount order, reverse disposal, and reverse rollback after a mount failure.
