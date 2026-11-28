# Migration unit u003: API session controller object layer

This unit ports `packages/api/session-controller/src/types.ts`,
`client/sessions/session.ts`, `client/sessions/manager.ts`,
`client/sessions/service.ts`, and the Session Controller shell behavior in
`src/index.ts` that can be implemented without taking ownership of neighboring
controller units.

## Implemented behavior

- Browser/Host wire vocabulary in `wire.rs`, including branded ids, session
  list/search/create/fork/prompt/attachment/queue/cancel/history/projection/
  control payloads, assistant-stream baselines, and exact camelCase/discriminant
  JSON encoding.
- Contiguous event windows in `events.rs`: replace/prepend/append revisions,
  synchronous deltas, `hasMore`, transient live-chunk rows, and assistant
  settlement replacement.
- Projection stores in `projections.rs`: higher-seq-wins rows, cached checkpoint
  fill, baseline seeding, clearing omitted capabilities only when not superseded,
  key and any-key subscriptions.
- Assistant-stream folding in `assistant_stream.rs`: reconnect baselines,
  compact stream expansion, transient fractional sequence placement, durable
  settlement staging, gap rebaseline detection, abandonment, and publication of
  contiguous durable entries.
- Resident Sessions in `session.rs`: open/resync/disconnect generations,
  history paging and turn-jump buffering, prompt echo admission/retirement,
  subagent routing, attachment decoding, queue/cancel/rename/command calls,
  running/blank/error reconciliation, and snapshot subscriptions.
- Catalog management in `manager.rs`: lazy instances, target/address resolution,
  engagement preservation, ordered baseline merging with in-flight mutation
  replay, projection refresh, list events, control frames, reconnect repair,
  lineage flattening, and cached immutable list snapshots.
- Client reference allocation in `service.rs`: source/facet/connection retention
  counts, exact-generation scope identity, independent reference readiness and
  release, final-reference teardown, catalog rows for catalogued subagents,
  display-title derivation, and fork-title incrementing.
- Host endpoint shell in `host.rs`: remote-access filtering for list/search and
  control frames, prompt content and time-zone wire validation, retry/user
  source normalization, migration preflight, desktop path verification and
  error mapping, and pass-through ports for neighboring controllers.
- Package metadata locales in `locale.rs`: the exact English, German, Spanish,
  French, Japanese, Portuguese, Russian, and Chinese title/description assets
  shipped under `packages/api/session-controller/locale`.

## Integration contracts owned by other units

`remote.rs` intentionally defines the narrow transport surface consumed here:
`SessionNamespace`, `SubagentsNamespace`, `CommandsNamespace`, and
`SessionEventStreamFactory`. A Typert/API-gateway unit must adapt the generated
remote client and the follow/prepend journal transport to those traits without
changing this object layer.

`host.rs` defines ports for command, history, state, list, filesystem,
native-desktop, migration, remote-access, and model-catalog behavior. Those are
integration facades, not replacement contracts: their owning migration units
must provide the authoritative behavior described by the TypeScript oracle.

`service.rs` uses a lightweight `AgentContext` value because Cordis fiber and
context creation belongs to the Cordis/client integration unit. The adapter must
preserve the same one-generation identity rule; retention and Session lifetime
are already implemented here.

## Known parity-sensitive integration work

- `canonical_client_time_zone` currently validates UTC and IANA name structure
  locally. The time-util owner must provide complete ICU/IANA canonicalization
  and alias resolution before host prompt admission can claim exact parity for
  obscure or aliased zones.
- Stream endpoints (`follow`, `observeEvent`, `observeProjections`,
  `observeState`) are represented as history/state/web ports and integration
  markers; their AsyncIterable transport implementations are owned outside this
  unit.
- Host composition/event registration in Cordis (`ctx.on`, plugin mounting,
  resource registration, background promotion tracking) must be wired by the
  host integration unit. The endpoint semantics those registrations expose are
  present in `host.rs`.
