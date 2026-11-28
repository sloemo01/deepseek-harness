# dsh-client-central-workflows

Central wiring of the workflow/subagent lane's Conversation surfaces into the
native GPUI client, owned by the `central-workflows-subagents` migration lane.
This crate is additive integration glue: every business rule lives in the
owning unit crate (`dsh-client-ui-workflow-run`, `dsh-client-ui-deliverables`)
and is only composed here.

## What is wired

- **Conversation event Definition registry** (`registry.rs`) — the oracle
  `ConversationEventRegistry` semantics: duplicate-kind rejection, fallback
  target validation, registration-order entries, identity-based idempotent
  disposal.
- **Definition-driven incremental engine** (`engine.rs`) — the oracle
  `ConversationNodeAssembler` event-dispatch layer: registration-order
  matching, exclusive claims resolved before acceptance (order-independent,
  with the verbatim double-claim and targetless-claim failures), fallback
  routing, the latest-key reuse rule, append-order validation, and
  start-then-updates replay.
- **Turn/Step location index** (`location.rs`) — the oracle
  `ConversationLocationIndex` single-pass scan, including payload-coordinate
  tracking and `turn/end` reason classification.
- **Workflow-run definition** (`workflow.rs`) — exact port of the oracle
  `workflowRunDefinition`, folding `tool-workflow/*` events into keyed
  `workflow-run` Chat nodes. Turn-abandonment (interrupted/forked) projection
  re-evaluates live as Turn boundaries arrive.
- **Deliverables turn definition** (`deliverables.rs`) — exact port of the
  oracle `deliverablesDefinition`: successful `write`/`edit`/
  `str_replace_editor` mutations, `deliverables/presented` and
  `workspace/changes` per-Turn accumulation, append-surface-only `tool/result`
  classification via the persisted `surfaceOp` marker. Read through
  `deliverables_turn_data(engine, turn)`.
- **Keyed Chat-node routing** (`chat.rs`) — typed routing decisions plus
  native `WorkflowRunPanel` construction glue for render sites.
- **Shell integration** (`apps/dsh-gpui`) — `HarnessShell` owns the registry,
  effects and engine; `apply_session_events`/`append_session_event` are the
  ingestion seams. `DSH_SESSION_EVENTS_JSONL` replays one committed session
  JSONL (snapshots/session format) through the real engine at startup, so the
  workflow surfaces render exact durable behavior keylessly. Subagent
  navigation intents are recorded in a drained mailbox rather than dropped.

## Deliberate scope boundaries and owning lanes

- **Publication cadences, transient settlement, window prepend, grouping,
  view builders**: oracle assembler subsystems owned by the
  ui-conversation/assembler lanes. The append-only contiguous path wired here
  is exact for live tail consumption.
- **`buildLocationData` store materialization**: the oracle publishes
  deliverables/schedule turn data into keyed per-turn observable stores.
  Here the typed `deliverables_turn_data` accessor exposes identical facts;
  the store materialization belongs to the conversation-engine lane.
- **schedule-created turn definition** (`scheduleTurnDefinition`): its fold
  (`scheduleCreateCardModel`, `PartialArguments`, `ToolResultNode`) is not yet
  ported — owning units `rust/crates/client/ui-schedule/src/units/u149a`–`u149c`
  are placeholders of the schedule lane. Wire it here once they land.
- **Subagent catalog/sidebar, team board, jobs panel sections, skill
  toolview/user-text seats**: these register into sidebar-right tabs,
  `conversation.session.panel.*`, and `tool.call.toolview` seats owned by the
  sidebar/session-panel/tool-view lanes. Their unit glue exists
  (`ui-subagent::u156a::plugin`, `ui-agent-team::u157a::integration`,
  `ui-jobs::u158a`); binding requires those infrastructure lanes.
- **Backend workflow execution** (`crates/workflow/*`, `crates/subagent/*`):
  host-side service composition is owned by the host/profile lanes.

## Validation

`cargo test -p dsh-client-central-workflows` covers oracle projection parity
for workflow-run (phases, abandonment, parallel runs, phase-identity
collisions), deliverables (mutation validity, failure/replacement exclusion,
turn independence, presented/changes attachment), location resolution, and
the dispatch contract (`tests/engine_contract.rs`: claims, fallback, key
reuse, unstarted contexts, registry rebuilds).
