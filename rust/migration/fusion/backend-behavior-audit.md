# Backend behavior contracts for the Rust rewrite (Fusion track 2)

Audit of the TypeScript backend at `gpui-rust-rewrite` (`4742eb2cf2`, backend sources identical to `master` `4b399c39a6`). It is an implementation-oriented contract for Rust agents porting the backend. It does not edit any `rust/crates/**/src/units/uNNN` implementation unit.

Legend: **[V]** verified by reading the cited source/JSDoc/doc in this audit. **[I]** inference or recommendation for Rust that is not stated in source. Cited `type-equiv` blocks in `docs/subsystems/*.md` are drift-checked against source by `verify-type-equiv`, so they are treated as source-equivalent.

## 0. Oracle sources (read these before porting a domain)

| Domain | Primary contract | Code |
|---|---|---|
| Composition | `docs/architecture.md`, `docs/cordis-primer.md`, `packages/boot/app-boot/README.md` | `vendor/cordis/src/{fiber,events,context,registry,service}.ts`, `vendor/loader/src`, `vendor/include/src` |
| Agent / loop | `docs/subsystems/core.md`, `packages/core/agent-loop/README.md`, `docs/agent-lifecycle.md` | `packages/core/agent/src/types.ts`, `packages/core/agent-loop/src/{index,agent,inbox,assistant-stream,runtime-context}.ts` |
| Session log | `docs/subsystems/session.md` | `packages/core/session/src/{types,index,surface,validation,repair,fork,request-header,tool-history}.ts` |
| Tools | `docs/subsystems/tools.md`, `docs/tool-execution-pipeline.md` | `packages/core/tools/src/{contracts,pipeline,batch,executor,error-codes,schema}.ts`, `packages/core/tool-executor-native`, `packages/core/tool-executor-ptc` |
| LLM / streaming | `docs/subsystems/llm-streaming.md` | `packages/llm/llm/src/{types,assembler,assistant-stream,error,adapter-failure,retry-policy,attribution}.ts`, `packages/llm/llm-retry` |
| Persistence | `docs/subsystems/persistence.md`, `docs/session-format-status.md` | `packages/session/session-persistence{,-jsonl,-sqlite}`, `packages/session/session-format*`, `session-format-vN-to-vN+1` |
| Compaction | `docs/subsystems/compaction.md` | `packages/compaction/{compaction,compaction-basic,compaction-tool-result-pruner,compaction-image-offload}` |
| Storage | `docs/subsystems/storage.md` | `packages/storage/{storage,storage-domain,storage-json,storage-sqlite}` |
| Profiles / bundles | `docs/architecture.md#profiles-and-bundles`, app-boot README | `packages/boot/app-boot`, `packages/bundle/*`, `packages/util/official-bundles`, `packages/util/package-manifest` |

Generated exhaustive catalogs (treat as golden tables for Rust codegen/tests): `docs/persistence-catalog.md` + `docs/persistence-schema.json` (every `SessionEventMap` member), `docs/config-catalog.md` (every plugin `Config`), `docs/tool-catalog.md` (every model-facing tool schema), the `cordis-surface` regions of `docs/subsystems/*.md` (every `ctx.<key>` service and event with its dispatch mode).

## 1. Plugin lifecycle and Cordis composition

### 1.1 Model [V]
- Every product part is a plugin, including the loop, LLM seam, tool registry, and session store (`docs/architecture.md#cordis`). No privileged core.
- A plugin is either a function plugin (`name`/`inject`/`Config`/`apply` named exports, no default export) or a `Service` subclass (default export) (`packages/AGENTS.md`). Mixing forms makes the Loader drop `inject` (postmortem 0001).
- Services claim a `ctx.<key>`; `inject` names required services and the plugin waits until they exist. Optional services are read with `ctx.get(name)`, never the property proxy.
- Registrations are effects: `ctx.effect()` / `ctx.on()` return disposers; registry `register()` returns the disposer. Disposal unwinds in reverse within one effect.
- Fiber states (`vendor/cordis/src/fiber.ts:177`): `PENDING, LOADING, ACTIVE, FAILED, DISPOSED, UNLOADING`. Derived state at `fiber.ts:603-605`: no uid → `DISPOSED`; `_error` → `FAILED`; runner epoch active → `ACTIVE`.

### 1.2 Event dispatch modes [V] (`vendor/cordis/src/events.ts:193-250`, `docs/cordis-primer.md`)

| Mode | Awaited | Order | Return |
|---|---|---|---|
| `emit` | no | registration order | none |
| `waterfall` | no (sync middleware chain; listener gets `(...args, next)`) | registration order, `prepend: true` first | yes |
| `parallel` | yes | concurrent | none |
| `serial` | yes | registration order | yes |
| `bail` | no | until first non-undefined | yes |

Waterfall listeners MUST call `next()` to delegate; returning without it short-circuits. Single-decision events (policy) short-circuit intentionally. Rust contract [I]: model each event as a typed registry with a mode enum; waterfall = `Fn(args, Next) -> R` chain; keep registration order stable and support prepend; dispatch mode is part of the public API and must be checked against declarations (the TS catalog has `@mode` per event).

### 1.3 Loader / config [V]
- `cordis.yml` rows: `name`, `id`, `config`, `disabled`, groups/includes. `!!js` (never `!js`) only inside `config` and `disabled`. `config` is interpolated after declared injections activate, against the plugin ctx; `disabled` at each mount decision against the loader ctx (`docs/cordis-primer.md#loader-configuration`).
- Misconfiguration fails loud at load; config is a validated schema (schemastery, `vendor/schemastery`).
- Startup/reload failure matrix is normative: `packages/boot/app-boot/README.md#startup-and-reload-failures`. Key rows: optional entry failures warn and continue; required entry failures make `boot()` reject with `StartupError` after disposal; HMR failures keep the prior instance/config; any detached unhandled rejection or uncaught sync throw is fatal (dispose app, exit nonzero, bounded terminal handoff).

### 1.4 Profiles and bundles [V] (`docs/architecture.md`, app-boot README)
- Profile = named composition at `$DSH_HOME/profiles/<name>`: `package.json` with `dsh.profile` (ordered bundle list), installed plugins, its own `cordis.patch.yml`, optional `compatibility.json`.
- Bundle = `package.json` `dsh.bundle.patch` (one file or ordered list); optional `dsh.bundle.platforms` (`darwin`, `linux`, `win32`, `wsl`); unsupported host skips the whole layer.
- Layer order applied to an empty entry list: profile's ordered bundles → profile `cordis.patch.yml` → home `cordis.patch.yml` → `--patch` overlays. A patch row targeting an id replaces its whole `config` or inserts new rows; unknown target prints a stderr warning; empty/comments-only patch file fails boot (`[]` disables). `preset` patches apply the same ops inside a preset's `config.plugins`.
- Shipped profiles: `web`, `headless`, `sdk`, `sdk-minimal`, `acp`; `dsh-base` is the first layer of all but `sdk-minimal` (which is a standalone explicit tree). `plugin` is reserved for the management command.
- HMR is YAML-controlled: base enables `dsh-hmr`; headless/SDK/ACP disable; `sdk-minimal` omits it.
- Plugin admission: `engines.dsh` range alone, else every `peerDependencies` on `@deepseek-ai/dsh*` must match the runtime version; denial happens in the launcher's copy of the composition, no files change; `compatibility.json` maps exact `pkg@version` → exact DSH versions; malformed file never blocks start.
- `.env` layering: cwd file > home file, both below inherited env; process-shaping vars (`PATH`, `DSH_*`, `XDG_*`) rejected from files.
- `dsh --profile <p> --dump-config` prints the composed list with `!!js` verbatim and per-layer provenance comments — a direct parity oracle for the Rust composer [I].

Rust contract [I]: keep YAML rows and patch semantics byte-compatible so existing user `cordis.patch.yml` files keep working. `!!js` cannot be evaluated natively; decide explicitly (embedded JS engine, a restricted expression evaluator, or a documented break plus upgrade guide). This is the largest compatibility risk in composition.

## 2. Agent registry, handles, ownership

[V] `packages/core/agent/src/{index,types}.ts`, `docs/subsystems/core.md`:
- `ctx.agents.create(CreateAgentOptions)` / `resume(ResumeAgentOptions)` → `AgentHandle { agent, dispose() }`. The disposer is a capability; the factory provider is also a structural owner and drains every handle on unload. `dispose()` stops the loop, awaits exit, unregisters, removes the session from the store, then unwinds the scoped ctx.
- The loop registers itself via `ctx.agents.setFactory()`; consumers never depend on `agent-loop`.
- Init order (shared create/resume, rollback-covered): construct agent + scoped ctx around the acquired Session → store constructor history → enter SessionStore → complete `session/created` → await `setup(agentCtx, agent)` (may return a sync commit invoked right before publication) → register → serial `agent/created` (`SessionStartSource`: `startup|resume|clear|compact`) → queued work may run. Setup rejection, commit throw, or owner disposal unwinds, removes the Session, preserves restored pending input and already-stored events.
- `Agent`: `id: SessionId`, `options`, `session`, `model`, `inbox`, `status: 'idle'|'running'`, `ctx`, `cancel(cause, {keepInbox?})`, `whenIdle()`, `runMaintenance(task)`, `send(message, target, wakeup)`, `followup`, `steer`, `inject` (fixed presets of `send`).
  - `followup` = next-turn + wake; `steer` = next-step + wake; `inject` = next-step, no wake.
  - `runMaintenance` throws synchronously if a driver or another maintenance task owns the agent; status stays `idle` during it; waking input waits until it settles.
  - Disposal is not a status; it emits `agent/disposed` and removes from registry.
- `AgentOptions { provider?, model?, reasoningEffort?, maxTokens? }`; route needed before prompt assembly. `maxTokens` positive safe integer.
- Model selection projection (`ModelSelectionProjectionState { lastUsed, pending }`): `model.current()` precedence = recorded choice > last request > live options. `model/selection` event records a complete choice; a matching `request/header` clears `pending`; adapter-defaulted effort is omitted so it re-resolves.
- Initiator scope: driver runs inside `ctx.agents.withInitiator(agent, ...)`; presence is not authorization.
- `turnBoundaryOf(session)` → `TurnBoundaryProjection { openTurnStartSeq, lastStepStartSeq, lastStepBoundary, lastTurn }`, readable without a live Agent.

Rust contract [I]: `AgentHandle` = owned guard whose `dispose` is async and idempotent; registry holds `Weak`/ids only. Use task-local (not global) initiator context. Shutdown must cancel and await active work even when queue cleanup fails, before releasing resources (`docs/architecture.md#events`).

## 3. Inbox semantics [V]

(`packages/core/agent-loop/src/inbox.ts`, agent-loop README, `docs/subsystems/core.md` Inbox)
- Two ordered lists `nextTurn`, `nextStep` of `UserMessage` (identified, frozen, `id: MessageId`, `source`). `MessageId` unique across both lists; duplicates rejected.
- Every mutation commits exactly one normalized `agent/inbox/spliced` session event; the projection folds synchronously so the live view reflects it when `Session.append()` returns.
- Live notifications: insertion → `agent/inbox/inserted { message }`; ordinary removal/`clear()` carry `outcome: 'canceled'` and emit `agent/inbox/discarded { message }`; claiming is a pure deletion (no outcome) + `agent/inbox/claimed { message, turn }`. `replace` with a different identity emits discarded(old) then inserted(new). `clear()` clears next-step before next-turn.
- Claim rule: at a turn boundary, atomically claim all next-step input plus exactly one next-turn prompt; between steps claim only next-step input. Input inserted after the claim stays pending; claimed messages omitted by the final pre-step decision remain removed.
- A wake submitted while idle always opens a turn boundary even if the message is cleared before claim. Waking input after active cancellation is queued and runs when the aborted activity converges to idle; a `disposed` cancel leaves it parked.
- `inject` while idle stays pending until a waking delivery; may miss a request whose pre-step already claimed.
- The `inbox` projection is registered for the AgentLoop service lifetime (cold reads without live Agents).

## 4. Turn / step loop and durable event order

### 4.1 Canonical order [V] (`docs/architecture.md#turn-flow`, `docs/agent-lifecycle.md`, agent-loop README "Turn and step flow")

```text
agent/status running (live)
turn/start {turn}                                  durable
  claim → agent/inbox/spliced (pure deletion) + agent/inbox/claimed* (live)
  ctx.tools.resolve({agent, modelSelection, signal})   once per proposed step
  system-prompt/assemble (waterfall) with step tool set
  agent/pre-step (waterfall) → reject | enter(messages, startsRequestSeries?)
    reject, or first enter with empty batch → close turn, no step
  step/start {turn, step}                          durable
  agent/request (deprecated waterfall; may not change provider/model/effort)
  llm.prepareCall(config, signal)
    — cancellation during agent/request or prepareCall commits neither system nor users
  system/message*  (systemUpdates() writes; rebuild after compaction)   durable
  user/message*    (accepted batch; runtime-context candidate replaced in place) durable
  request/header (when changed / new series) , request/context (when route/capacity/update-mode changed) durable
  derive + freeze request = header.config + deriveMessages() + header.tools  (no `system` field)
  llm/stream (waterfall) → agent/assistant-stream start, chunk* (live)
  assistant/message {stream, usage?, interrupted?}  | assistant/attempt {stream}   durable
  agent/assistant-stream end {outcome: committed{eventType, seq} | abandoned}  (live, after durable)
  on failure: agent/request-error (waterfall) → {kind:'retry'} | undefined
     retry: re-prepare + reconcile retained assembly; no repeat of assembly/pre-step/user admission
  tools: classify each pending call (parallel|exclusive) → barriers + bounded rolling pool
     tool/call (logged before execution)  → pre → guards → execute → post → tool/result (model order)
  step/end {turn, step}                            durable
  dispose step tool set
  natural stop & next-step empty → agent/turn-stopping (serial)
  pending next-step input / tools owe a request → claim → agent/pre-step → next step
turn/end {turn, reason}                            durable
agent/status idle (live)
```

### 4.2 Invariants [V]
- Turn = zero or more steps; it opens before its first input is claimed. Step = one model request + its tools.
- Every model-visible input is a durable event before the request is derived ("model-visible ⟺ logged"). The request is a pure function of the log (`request/header` + derived surface).
- `assistant/message` records every successful provider call, including content-less and `max-tokens`; empty content is excluded from derived history. Failed/retried/cancelled/stream-error attempts without a surface message record `assistant/attempt`. Live chunks are transient; hard process loss before settlement leaves no durable attempt.
- Each attempt emits one `start`, every `chunk` only after the matching durable assistant-frame settlement, exactly one `end`; final assembly or message-append failure settles as `aborted`/abandoned; `committed` follows the durable event. `revision` is monotone per attached Agent lifecycle; `index` dense from 0.
- Cancelled mid-stream: append `assistant/message` with `interrupted: true` carrying `BlockAssembler.interruptedBlocks()` (non-whitespace text/reasoning only, no tool calls).
- `max-tokens` finish drops all tool calls (unsafe to execute) and prunes replay envelope entries at the same positions; any `max-tokens` step makes the turn end `max-tokens`.
- First system commitment always reserves surface node 0, even when empty; empty head stays logged but produces no model message. After a logged compaction summary, the next accepted attempt (including a retry) clears retained system additions and replaces node 0 with the full prompt via ordinary `system/message` events; rejection/cancel before it leaves rebuild pending across restart.
- `startsRequestSeries` on enter → fresh `request/header` with reason `series` (or `change` + `startsSeries: true`). Wrapping listeners must preserve it (`{...decision, messages}`).
- Runtime context: `<system-reminder>` user message; first/later snapshot preambles and the "none" text are pinned in agent-loop README "Runtime context reminders"; closing `system-reminder` tags in text are escaped; unchanged contributions emit nothing.
- `maxParallelToolCalls` (default `10`, `1` = serial) is volatile config read per batch and overrides executor config.
- No built-in turn budget.

### 4.3 Turn end reasons [V] (`TurnEndReasonMap`, `docs/subsystems/session.md`)
`completed`, `aborted {reason: TurnEndCancelCause}`, `blocked`, `error {error: LlmFailure}`, `max-tokens`, `interrupted` (only resume/cold-read repair, never live), `forked` (only fork seeds). `TurnEndCancelCause = AgentCancelCause | {kind:'legacy'}`; `AgentCancelCause = user | parent | hook{reason} | disposed`. Non-LLM errors are flattened to `{message: errorChain(error), code}` with `code` = `TOOL_ACTIVATION_FAILED` for a failed tool condition, else `UNKNOWN`. The map is merge-extensible: Rust must keep an `Other(String, JsonValue)` arm [I].

## 5. Cancellation [V]

- `cancel(cause, {keepInbox})`: clears pending inbox (logged canceled splices) unless `keepInbox`, aborts active turn or maintenance task. First cause wins per activity. No active activity → no-op, does not arm later work. Queue-write failures still abort and then propagate.
- The live `AbortSignal.reason` is the caller's cause object; `turn/end` stores a fresh copy `{kind, reason?}` (keeps transport-added `stack` out of the log).
- Cancellation during `agent/request`/`prepareCall` commits neither pending system nor users.
- Undispatched model tool calls after cancel get a synthetic `tool/call` + result pair with code `ABORTED_BEFORE_DISPATCH`, text `Error: tool call aborted before dispatch` (`packages/core/tools/src/{contracts,batch,pipeline}.ts`).
- Provider stall: remote adapters expose `streamIdleTimeoutMs` (default 5 min); watchdog only while iterator `next()` is outstanding; its expiry → `TIMEOUT`; an earlier caller abort stays `ABORTED`.
- Tool executors never settle while started work runs; `tools/execute` wrappers may replace but not remove the signal; registry re-fuses caller signal.

Rust contract [I]: one `CancellationToken` per activity carrying `Arc<AgentCancelCause>`; child tokens per step/tool; never drop an in-flight tool future on cancel — signal and await it.

## 6. Error behavior [V]

- Final adapter selection/dispatch/iteration failures become terminal finishes and enter `agent/request-error`; handled → `{kind:'retry'}` without `next()`; unhandled → terminal `turn/end error`.
- Middleware, result-processing, tool, and other extension failures stay thrown and close the turn directly; plugin failure ends the turn, not the loop.
- Failed-step repair before closing: each unanswered assistant tool call gets an error result — recorded `tool/call` without result → `TOOL_OUTCOME_UNKNOWN` ("Its outcome is unknown." …); no call record → `TOOL_NOT_STARTED` ("…interrupted before the Harness recorded it as started. Retry it if it is still needed."). Committed results stay; started dispatches settle first; the turn keeps the original failure (`packages/core/session/src/repair.ts`).
- `LlmFailure { message, code, status?, providerRetryAfterMs?, requestId?, offloadImages? }`. Canonical codes seen: `CONTEXT_WINDOW_EXCEEDED`, `EMPTY_RESPONSE` (retryable), `TIMEOUT`, `ABORTED`, `IMAGE_OFFLOAD_REQUIRED`. Adapters either throw `LlmError` or end with `finish {kind:'error'|'aborted', failure}`; `LlmRuntime.stream()` normalizes throws to terminal finishes.
- One adapter call = one provider attempt; library retries disabled. Retry policy lives in `dsh-llm-retry` (`ResolvedRetryPolicy` `normal` default 5 retries | `always`), recorded as `llm/retry` events.
- Tool failures: `ToolExecutionFailure { isError: true, error: ToolFailure{message, info?{name, code, reason?}}, content, meta?, additionalContexts? }`; durable `tool/result.error` allowed only when `isError`. Pipeline/snapshot throws are normalized to `isError` before `finalizeContent`. Error codes: `packages/core/tools/src/error-codes.ts`.
- Coded errors use `HarnessError` (`packages/util/error`). Session append throws synchronously on invalid input before the log changes.

## 7. Tools pipeline [V]

(`docs/subsystems/tools.md`, `docs/tool-execution-pipeline.md`)
- `ToolDefinition` = `ToolSchema` + `execute` + optional `projectContent`, `finalizeContent`, presentation callbacks; built via `defineTool`. Registration options `when(ToolActivationContext)` decide step admission; rejection fails step preparation.
- `ctx.tools.resolve()` once per proposed step → `ResolvedToolSet { dispose(), view(scope) }`; governs declarations, executor sections, and every call including PTC subcalls; disposed after the batch settles.
- `ToolExecutor { sections?, describe(tools) -> {schemas, knownNames}, execute(ToolBatchInput) -> ToolBatchResult }`. `ToolBatchInput { calls, signal, maxParallelToolCalls?, agent?, toolSet?, log?{turn, step} }`; without `log` no root call/result events. Result `{ results (input order, incl. skipped on abort), additionalContexts, concluded }`. Internal failure → reject `ToolBatchExecutionError` after draining, preserving committed outcomes.
- Per call: `tool/call` logged first (raw `arguments` string, unparsed) → args materialized as lossless JSON and deep-frozen, token assigned → `tools/pre-execute` waterfall (`allow|deny{reason, info?}|cancel|ask{reason?, displayReason?}`) → `ask` resolved by `ctx.approval` (only `allowed-once` proceeds; missing service/agent → deny) → monotonic `ToolGuard`s (deny-only) → `tools/execute` waterfall (around) → body (may emit tool-owned events, `fs/write-intent`/`fs/edit-intent`) → `projectContent` → `tools/post-execute` (`accept{content?|value?}|block{feedback, info?}`) → normalization → `finalizeContent` (exactly once) → `tools/result` (sync, frozen) → durable `tool/result` → presentation.
- Arguments are never rewritten. `additionalContexts` are injected as `user/message` after all recorded results of the batch (FIFO). `concludeTurn()` on success stops the loop after committing the batch.
- Scheduling: `ToolExecutionMode` `parallel|exclusive`; exclusive calls are barriers; parallel use a bounded rolling pool; results recorded in model order; reclassify before start; same-name replacement/new restriction stops unstarted calls.
- PTC: reserved `run_code` transport; sub-calls carry parent token, ids `<parent>:ptc:<n>`, log `tool/ptc-dispatch`, omit `additionalContexts`; with PTC executor a model-direct native tool name → `UNKNOWN_TOOL`.

## 8. Session log, storage, persistence

### 8.1 Session [V] (`packages/core/session/src`, `docs/subsystems/session.md`)
- Append-only; `seq = log.length` contiguous; `time` epoch ms; `SessionEvent` is a discriminated union over `type`. `ignorable?: true` marks skippable unknown types; an unknown type without it MUST refuse reconstruction.
- Surface events (`system/message`, `developer/message`, `user/message`, `assistant/message`, `tool/result`) require `surfaceOp`; others forbid surface fields. `assistant/message` forbids `sourceEventSeqs`.
- `append()` validates lossless JSON (rejects BigInt, functions, undefined, `-0`, non-finite, cycles, sparse arrays, Map/Set/Date/class instances), canonical `request/header` (no `system`, omit `tools: []`, `adapterDefaults: {}`), tool-error consistency, and surface rules — synchronously, before mutation. Reentrant append during publication rejects. Observers are notified synchronously; observer failures are contained per listener. Batch `append(inputs[])` validates all first.
- `deriveMessages()` is cached and returns a fresh array of shared deep-frozen messages; compaction `replace` shadows nodes.
- `session/end-seed` (only constructor/`buildForkSeed` create it) separates inherited/restored history; last `{inherited: true}` marker = fork cut.
- Fork: `ctx.sessions.fork(source, boundary?, childId?)`; rejects a prefix ending inside an open turn; closes open tail with `forked`.
- Plugin records: `plugin:<segments>` types, always `ignorable: true`.
- Turn boundaries do not await flush; `dsh-session-checkpoint-policy` owns per-request durability.

### 8.2 Persistence [V] (`docs/subsystems/persistence.md`)
- `SessionPersistence`: `create/open/stat/list/export`. All IO goes through a single-owner `SessionHandle { id, header, inheritedEventCount, access, read(offset?, length?), append(events), flush(), close() }`.
- `append` requires first `seq` == stored next-seq; best-effort; only `flush` promises crash durability and cross-process materialization. `close` idempotent, uncancellable. One write handle per id across processes (`SessionAlreadyOwnedError`, `SessionOwnershipLostError`, `SessionReadOnlyError`, `SessionHandleClosedError`).
- Freshness: after append/flush resolves, any later read on the same backend instance sees ≥ that prefix; reads never backtrack.
- `session/event` routes into a bounded write-behind window without blocking producers.
- Crash: never truncate an open turn; return the valid contiguous prefix (torn physical tail dropped). Resume (write owner) appends `turn/end {interrupted}`; read-only observers synthesize closers in memory only.
- Format: JSONL v0 `session.jsonl[.zstd]`, v1+ `session.vN.jsonl[.zstd]`; generation paths are never renamed/replaced/deleted; open selects the highest generation, refuses future versions, composes adjacent `vN→vN+1` migrations; write-open publishes a version-named successor beside the source. SQLite uses monotonic `SCHEMA_VERSION` and owns prefix sharing for forks. Current version: `docs/session-format-status.md`.
- Known limitation: root shutdown with an active Agent may leave the final `turn/end` unpersisted.

### 8.3 Storage (non-session) [V] (`docs/subsystems/storage.md`)
`ctx.storage` hub over `StorageBackend { kv?, close() }` (one medium; `close` idempotent, drains writes). Domains are declared once via `DomainSpec { name (UNIT_NAME_RE), version, ... zod schemas }`; `ctx.storageDomain` facility; `domain/changed` emit. Backends: JSON file tree, SQLite.

## 9. Compaction and context

[V] `docs/subsystems/compaction.md`, `packages/compaction/compaction-basic/README.md`, `docs/architecture.md`:
- Log-only `compaction/start {turn|null}` → summarization → `compaction/summary {summary, rawOutput?, llmStreamCall?, shadowedRange, shadowedSeqs, shadowedTokenCount, provider, model, maxTokens?, usage?}` → summary `user/message` with `surfaceOp` replace → `compaction/end {turn|null, error?}`. Lock released last; unmatched start before a newer `session/end-seed` is stale; a live unmatched start blocks all entry points.
- `shadowedRange` is a surface-position span (start may be > end); `shadowedSeqs` is authoritative.
- Triggers: `agent/pre-step` pressure (`CompactionTrigger 'pressure'`) and `agent/request-error` only for `CONTEXT_WINDOW_EXCEEDED` (`'context-overflow'`). Optional tool-result pruning runs before summary selection. Retry only when pruning/summarization advanced the surface replacement generation; otherwise the original error stays.
- `image/offload` (compaction-image-offload) targets `{seq, imageIndexes}`, pure message projection, no `surfaceOp`; driven by `IMAGE_OFFLOAD_REQUIRED.offloadImages`.
- Context plugins (`packages/context/*`) contribute through `agent.inject()` / prompt sections / runtime-context facts; all land as logged events.

## 10. Streaming / LLM seam [V]

- `StreamChunk` closed union: `block-start`, `text-delta`, `reasoning-delta`, `tool-call-delta {id, name?, argumentsDelta}`, `block-end {block}`, `usage`, `finish {reason, replayState?}`. Rust: closed enum, exhaustive match.
- Adapter rules: usage before finish, nothing after finish; tool args stay raw JSON strings; empty `stop` with no blocks → `EMPTY_RESPONSE`; `User-Agent` from `attributionHeaders()`; replay envelope `{response, blocks?}` aligned to emitted blocks.
- `TokenUsage` counts are disjoint (`inputTokens` excludes cache reads/writes).
- `BlockAssembler` (`packages/llm/llm/src/assembler.ts`) tolerates delta-only streams; deltas after `block-end` ignored; finish defaults to `{kind:'stop'}`.
- Compact durable streams: `AssistantStreamAccumulator` merges consecutive same-block deltas into one record with `time0` and exact gaps; `expandAssistantStream()` must reproduce the exact timed chunk list (strict validation). Rust must serialize these records byte-compatibly (`packages/llm/llm/src/assistant-stream.ts`).

## 11. Lifecycle / disposal checklist [V unless marked]

- Every registration returns a disposer; registry contributions have HMR-safety tests (dispose fiber → removal observed).
- Publish state only at commit point; notifications after success.
- Agent teardown: caller unload, factory unload, and handle disposal await the same teardown; closing events commit before Session removal; persistence handle closes after the driver commits closing events.
- Factory unload: global registrations may vanish before teardown; retained handles stay readable through scope cleanup.
- Shared state hangs on a service/instance; no module-level singletons (`packages/AGENTS.md`). [I] In Rust: no `static`/`OnceLock` mutable registries; pass `Arc<Service>` through the context.

## 12. Rust porting guidance and risks [I]

1. Port order: cordis (fiber/events/effects) → session (types, append validation, surface, derive) → llm types + assembler + stream compaction → tools pipeline → agent registry + loop → persistence JSONL → compaction → profiles/loader.
2. Golden tests: replay `snapshots/` recorded sessions (keyless, `pnpm run test:snapshot`) and compare emitted durable event sequences byte-for-byte (after `time` normalization) against TS; compare `--dump-config` output per profile; round-trip every `docs/persistence-schema.json` event.
3. JSON fidelity: lossless-JSON rules (no `-0`, key order preserved, integer safety) require `serde_json` with `preserve_order` and `arbitrary_precision` or a custom value type.
4. Merge-extensible maps (`SessionEventMap`, `ContentBlockMap`, `MessageSourceMap`, `FinishReasonMap`, `TurnEndReasonMap`, `LlmRequestPurposeMap`) need open enums with an opaque fallback; closed unions (`StreamChunk`, `PreToolDecision`, `PostToolDecision`, `PreStepDecision`) are closed Rust enums.
5. Waterfalls are synchronous in dispatch but listeners may return promises in TS; [I] model `next()` as `async` to preserve awaited middleware (e.g. `agent/pre-step`, `tools/execute`).
6. `!!js` expressions in config and Node-based plugin import/resolution have no native equivalent; this blocks "100% native" parity for third-party plugins and must be a recorded decision.
7. Highest-risk ordering details: chunk frames only after durable settlement; synthetic `ABORTED_BEFORE_DISPATCH` pairs; failed-step repair codes; system node 0 rebuild after compaction; inbox splice normalization.
