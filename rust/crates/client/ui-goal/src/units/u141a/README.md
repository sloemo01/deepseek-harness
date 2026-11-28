# Goal surface (u141a)

This unit owns the native Rust implementation of `packages/client/ui-goal`:
the composer goal strip, process-local activation ordering, `/goal` command
input projection and bubble, confirmed command references, mutation verbs, all
eight goal dictionaries, and the registration facts for the browser-half
plugin. It contains no browser, WebView, React, or TypeScript runtime.

## Platform-neutral behavior

- `GoalSnapshot`, `GoalProjection`, `GoalView`, `GoalRef`, `Phase`, and
  `Activation` preserve the oracle's wire-style field names and compare-and-set
  identity model. Durable state and process-local activation remain separate.
- `GoalActivationSource` implements first-observer start / last-observer stop,
  projection/running/activation/reset subscription lifetime, read epoch
  invalidation, remote-failure silence, rejection warning forwarding, and the
  exact activation event versus authoritative read ordering. `same_snapshot`
  and `create_goal_activation_source` mirror the oracle checklist.
- `GoalActions` reads the projected CAS reference inside every verb future.
  A missing projection returns `no current goal to mutate (no-current-goal)`
  without touching the Remote adapter.
- `Strip` owns GoalBar interaction state: single-flight pending actions,
  identity-change edit invalidation without cancelling the flight, committed
  clear hiding for the exact cleared id only, trimmed edit submission, and
  localized failure text supplied by settlement.
- `slots` preserves the tri-state projection boundary (`Loading`, `Empty`,
  `Ready`) and the pure GoalDock overlay rule: activation is exposed only for
  the same goal id and revision.
- `goal_command_text`, `start_command_input`, `update_command_input`, and
  `build_view_node` preserve the `/goal` command projection, including trailing
  parser whitespace removal, internal newline preservation, `seq - 0.1`, and
  visible chat-node metadata.
- `match_command_reference` implements the original UTF-16 coordinate rules:
  the slash-boundary gate, exact `/name` validation, whitespace boundaries,
  nearest-start selection, and longest-end ties.

## Native rendering adapters

`GoalStrip` is the GPUI adapter for GoalBar. It renders the phase glyph,
localized phase label, truncated objective, error line, edit/clear/pause/resume
icon actions, tooltips, focus rings, blocked-reason tooltip, inline editor, and
keyboard interaction. Enter (including platform-modified Enter) saves,
Shift+Enter inserts a newline through the shared editor, and Escape cancels
including during a pending action. Successful mutations still arrive through
the Session projection rather than optimistic replacement.

`goal_command_input_view` renders the right-aligned `/goal` echo with the
confirmed leading command token in the code face and the remainder in body
text. `GoalCommandReference` renders the display-only inline command chip.

## Assembly contract

Implement `GoalRegistry` in the application registry and install in this order:
command-input definition, UserText rule, dictionaries, command-reference
renderer, command-input renderer, then goal dock. Keep the returned
`Registration` in the plugin scope; dropping it disposes contributions in
reverse order. The host entry is inert (`apply_host`).

The registry adapter must connect these existing native surfaces:

- register the eight dictionaries under namespace `goal`;
- register the command input definition at kind `goal-command-input`, target
  `chat`, and renderer key `command-input`;
- register the UserText rule id `command`, order 20, and renderer key `command`
  at priority 100;
- register the input dock id `goal`, order 10, locale `goal`;
- implement `ActivationHost` over the session projection, running snapshot,
  retained/open-session live goal read, activation event stream, connection
  reset stream, warning sink, and local UI executor;
- implement `GoalMutationHost` over the generated Remote goal verbs and convert
  `ActionOutcome` failure text with `failure_text` before `GoalStrip::settle`.

## Verification boundaries

The lane crate is not yet mounted by a workspace-native conversation registry,
so end-to-end slot injection and captures are outside this ownership boundary.
GPUI has no browser-style ARIA/role metadata seat in this crate version; the
localized accessibility strings are computed but host accessibility adaptation
remains a boundary requirement. Tooltip portal placement/delay, native scroll
behavior, text wrapping/grapheme shaping, and the conversation column solver
are owned by shared native infrastructure. The editor uses the shared GPUI
composer input for selection, IME, undo, and keyboard behavior; its outer goal
strip chrome reproduces the InlineEditor dimensions and border, while the
shared input owns its native text metrics.
