# Migration unit u006c: interaction user-questions

This unit ports `packages/interaction/user-questions` to native Rust. It implements the service-owned behavior rather than an Electron/WebView or JavaScript compatibility shim.

## Implemented behavior

- Exact client-safe question, option, intent, answer, projection-view, foreground-wait, and late-reply payload shapes, including camelCase wire names and optional-field omission.
- The stable `UserQuestionError` taxonomy and provider-failure classification: restored transported user-question errors, abort normalization, coded non-user harness errors, and `PROVIDER_ERROR` wrapping.
- The complete pure Session fold for timed `ask_user_question` calls: timed-schema detection through the `timeout` parameter, legacy-schema exclusion, header transitions, open/continued transitions, pending and `TOOL_OUTCOME_UNKNOWN` recovery, answer-batch settlement, failure removal, PTC sub-dispatch continuation, late-reply settlement, strict checkpoint/wire validation, duplicate active-call rejection, inherited-prefix exclusion, and state version `2`.
- The foreground `TimedQuestionWait` state machine: host-clock deadlines, parent cancellation, one-frame client claims, claim suspension of the host timer, resumption of the original remaining duration after the final claim, idempotent close, and asynchronous completion.
- User-questions service validation and orchestration: exact intent validation diagnostics, exact live-root/subagent checks, waterfall delegation and HMR-safe answerer disposal, timed waits, duplicate-wait rejection, no-provider deadline behavior, late-reply construction, exact batch validation, queued-reply reservation, discard/admission/turn-end release, and disposal of live waits.

## Cross-lane integration contracts

The TypeScript package is a Cordis/Typert service. Those platform owners are separate migration lanes, so this unit exposes narrow executable facades instead of stubbing them out:

- `AgentRuntime` must be backed by the real Agent lane. `inbox_contains_user_question_reply` must inspect both `nextTurn` and `nextStep`, and `steer` must enqueue with `Agent.steer` semantics.
- `LiveAgentRegistry` represents exact object identity through `Arc` identity. The Agent lane must bridge its canonical live instances; constructing a second object with the same id must remain stale.
- `UserQuestionProjectionStore` is only the per-session fold needed by this service. The Session-projection lane owns replay, subscriptions, checkpoint persistence, wire fanout, and must feed each Session event exactly once in append order.
- `UserQuestionAnswerer` is the native `user-questions/request` waterfall boundary. The Cordis lane owns plugin effects and full scope-target routing; registrations here preserve insertion order, global/agent filtering, delegation through `next`, and removal on drop.
- `AbortSignal` is the unit-local process-local cancellation facade until a shared native signal owner lands. Remote integrations project cancellation; they do not serialize the signal.
- Typert remoting must expose `answer` as a unary remote method and `attach_wait` as the cancellation-aware stream corresponding to `attachWait`.

## Deliberate native representations

Rust has no JavaScript object identity, `undefined`, prototype-chain `instanceof`, or exact `Error` object identity. Error causes are represented by serializable `ErrorFacts` containing the externally meaningful name, message, code, and transported-value projection. Runtime-only Agent and abort-signal values are explicit capability objects, not wire fields.

There is no UI in this package. The locale inventory contains only package metadata and there are no stylesheet, image, icon, animation, or GPUI render-tree assets in this unit.

## Validation

The unit includes native tests covering schema/fold behavior, timed-wait claims, service validation, waterfall disposal, late replies, and timed pending results. `cargo check -p dsh-interaction-user-questions` and `cargo test -p dsh-interaction-user-questions` pass in the shared migration target directory.
