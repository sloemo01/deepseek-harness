# Migration unit u002 — API Session Controller

Native Rust implementation of `packages/api/session-controller`'s assigned Host
and Client-controller behavior. The TypeScript sources remain the behavioral
oracle; this directory intentionally does not embed or execute TypeScript.

## Implemented behavior

- Browser wire vocabulary for session create/fork/prompt/rename/model/cancel,
  queue mutation, history pages/follow frames, passive state/wait values,
  control baselines and projection deltas, skill/model catalogs, search, and
  subagent addressing. Event payloads remain opaque JSON where the Session and
  LLM domains own the schema.
- Agent activation and creation orchestration: ordinary/subagent routing,
  per-session claim serialization, blank live/cold reuse, cwd conflict rules,
  preset resolution/selection, writer-held mapping, canonical project directory
  creation, image-admission serialization, and seeded fork creation.
- Session commands: workspace/cwd creation exclusion and attachment failure,
  model selection with background default persistence, rename error mapping,
  fork boundary selection and workspace inheritance, prompt retry recovery from
  durable inbox/user-message events, staged upload receipt resolution, image
  modality admission, empty continuation admission, queue edit/remove/steer,
  cancellation, and base64 image reads.
- Cold-safe list and authorized bounded search, including provider-call and
  cursor-repeat work budgets, stale cursor restart, visible-session filtering,
  UTF-16 query length validation, Unicode-code-point snippet truncation, and
  work-slice yielding.
- Passive history reads and subscriptions: address validation, migration-aware
  projection reads, assistant-output windows, gap-checked event adaptation, and
  readiness-first passive event/projection streams.
- Host control stream baselines and projection fan-out.
- Model and user-invocable skill catalogs without cold-Agent activation.
- Dense assistant-stream accumulation/compaction, reconnect baselines, client
  settlement matching, live event windows, and projection value merging
  (`sequenced` wins by higher seq; `cached` yields; baselines clear stale rows).
- Package locale metadata preserved as Rust constants in `locale.rs`.

## Integration contracts owned by neighboring units

This unit deliberately defines narrow facades rather than reimplementing other
domains. Integration agents must adapt these exact services:

- `AgentHostFacade`, `AgentFacade`, `CommandAgentResolver`, and
  `CommandAgentFacade`: native Agent/session lifecycle, inbox operations,
  maintenance exclusion, model selection, cancellation, and writer ownership.
  The resolver must return the same concrete live Agent object across lookups;
  prompt disposal checks depend on identity.
- `LlmRegistryFacade` and `LlmCommandFacade`: provider/model catalogs, exact
  route resolution, input modalities, reasoning metadata, and call-config
  validation.
- `WorkspaceRegistryFacade`/`WorkspaceFacade`: live membership, archive state,
  canonical paths, and attach failures.
- `ForkSeedFacade`: the exact Rust port of core Session `buildForkSeed`,
  including open-turn synthetic closers. This unit does not approximate it.
- `HistoryRuntimeFacade`: Session-query immutable observations, live projection
  snapshots, persistence stats, and projection-cache values.
- `SessionWireEventValidator`: core Session `validateSurfaceMetadata` and
  `validateSessionEventData`. `transport.rs` validates only the envelope itself.
- `AttachmentFacade`, `FileUploadFacade`, `SessionTitleFacade`,
  `CommandProjectionFacade`, skill registry/preset facades, and state runtime
  facades: same-named product services with the documented error categories.

The Gateway unit owns reconnecting physical streams, generation acceptance,
ordered journal repair, and snapshot-stream state machines. `transport.rs`
supplies the Session-specific validation, frame translation, buffered-page, and
repair-request behavior those machines consume.

## Known local integration gaps

- Passive `StateController` compresses the oracle's listener race into the
  `SessionStateRuntime` seam. The integrated runtime must implement live-over-
  cold redirection, one-second pending-input refresh, identity-checked idle
  races, and observation invalidation exactly; a naive adapter will change wait
  timing.
- `ListenerBuffer::next` cannot distinguish multiple consumers because it is a
  method on the buffer rather than a unique iterator object. Production
  integration should expose one consumer per buffer.
- Attachment facade implementers must use `AttachmentFailure` only for typed
  attachment failures; unexpected internal failures must map to an empty-code
  failure at the boundary until a richer cross-unit error type exists.
