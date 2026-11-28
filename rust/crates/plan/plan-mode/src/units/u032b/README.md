# Unit `u032b` — `dsh-plan-plan-mode`

Rust migration of `packages/plan/plan-mode/src/index.ts`, `types.ts`, `client.ts`, and `error.ts`.

## Implemented behavior

- **Projection:** the `plan` projection key, state version 5, strict persisted state and wire-view codecs, initial
  state, command lifecycle folding, `plan/mode` folding, sticky `entered`, and cropped `{ active, pending }` views.
  `command/run` without `args` is inert, only exact `command/done.kind == "success"` carries a selection forward,
  and a running command's target takes precedence over a settled outstanding selection.
- **Configuration:** exact `PlanModeConfig` validation and diagnostics for missing/non-string/blank `section` and
  unknown keys.
- **Controller:** pending selections keyed by session, immediate between-turn commits, queued in-turn selections,
  cancellation/no-op outcomes, boundary flush ordering, retry after failed durable appends, exact user notices,
  `plan:policy` and `plan:status` text, exit-tool admission, and `/plan` command result copy and steering order.
- **`exit_plan_mode`:** exact constants, markdown validation, parameters/output schema shapes, review-question
  payload including `intent.callId`, approve/keep-planning answer semantics, duplicate/missing answer handling,
  dismissal as turn-concluding success, reload-during-review failure, silent pending exit on approval, generic-card
  call/result presentation, and model-facing output copy.
- **Errors:** `PlanModeError` with the four oracle codes and stable `PlanModeError` name; distinct local failure
  variants preserve the oracle's tool-args, context-unavailable, plan-mode, user-question, cancellation, and
  passthrough failure classes.

## Integration facades

The neighboring runtime crates are generated placeholders in this workspace, so this unit deliberately does not
invent their public APIs. Integrators implement these narrow traits by delegating to the canonical lanes when they
land:

| Facade | Owning lane | Contract |
| --- | --- | --- |
| `PlanSessionFacade` | core `session` + `agent` + session projection | Supplies a unique session key, reads `PlanUnitState` for that session, reports the open-turn fold, durably appends `plan/mode`, injects notices into the session surface, and steers command-carried user messages. Append errors must propagate and must not clear pending state. |
| `PlanReviewChannel` | `user-questions` | Sends the review request after adding caller agent identity and cancellation signal; maps `UserQuestionError` code `ASK_CANCELLED` to `UserQuestionFailure::Cancelled` and propagates all other failures. |
| `TurnConcluder` | core tool executor | Invokes the execution context's `concludeTurn()` for a dismissed review. |
| registration glue | commands/tools/system-prompt/session-projection lanes | Register `/plan`, `exit_plan_mode`, prompt sections, and `PLAN_PROJECTION_DEFINITION`; call `mark_projection_ready` only after projection registration completes, invoke `on_boundary` only for accepted in-turn pre-step decisions, and call `dispose` with the plugin fiber. |

The TS `WeakMap<Session, ...>` is represented by `HashMap<PlanSessionKey, ...>`; facade implementations must use the
stable unique session identity, not an arbitrary display name.

## Validation

`cargo test -p dsh-plan-plan-mode` covers projection edge cases, exact copy, boundary retry semantics, prompt
transitions, review approval/revision/cancellation, presentation, and strict config validation.
