# Secret display

Native port of `packages/client/ui-secret-mask` (unit u140a): credential
recognition and masked display for sent user text.

## What is implemented

- `formats.rs` — the credential format table: literals, kinds (key block /
  address password / prefixed), validation shapes, and ASCII class bits.
- `tables.rs` — derived lookup tables built once behind a `OnceLock`: class
  bits per ASCII unit, per-literal arrays, proper-suffix overlap lengths, the
  grouped literal-only alternation source (no quantifiers, verified by test),
  and the last-two-code-unit ending tables.
- `scanner.rs` — the prefix-pruned linear scanner. Byte-oriented: every
  literal and class-relevant character is ASCII, and ASCII bytes never occur
  inside a multi-byte UTF-8 sequence, so byte comparisons are exact. Query
  offsets are byte offsets; the TypeScript original uses UTF-16 code units and
  both describe the same logical spans. Produces `SecretNode { start, end,
  masked }`.
- `masks.rs` — the display forms: eight readable characters for prefixed keys,
  complete masking for address passwords, and boundary-line-preserving key
  block masks; one mark per code point, line breaks kept.
- `rule.rs` — the `secret` user-text rule surface (id `secret`, order 0,
  forward-only `match`), mirroring the `UserTextRule` contract.
- `locales.rs` — the complete `secretMask` dictionaries for all eight locales.
- `view.rs` — the GPUI `SecretText` renderer: masked run split into kept text
  and mask segments, the per-value reveal state machine (holding the revealed
  value rather than a flag, so a reused element starts masked), and the
  interactive reveal/hide toggle with the eye glyph, localized accessible
  label, hover and focus-ring styling.

## Behavior verification

Unit tests port the TypeScript suite's recognition, masking, joining,
scheduling, and per-offset query cases, plus a deterministic fragment-generated
corpus (same generator and fragment set as the TypeScript equivalence harness)
asserting panic-free scanning at every byte offset and mask line-break
consistency.

## Deliberate adaptations and deviations

- The TypeScript scanner memoizes run ends, digits, and key-block ends per
  text; the memo is a constant-factor performance measure with no effect on
  results, and the port re-measures instead. Documented here as a deferred
  performance item, not a behavior difference.
- The user-name length cap counts chars rather than UTF-16 code units;
  different only for non-BMP user names exactly at the 256 boundary.
- The reveal toggle uses the product `eye-outline` / `eye-off-outline` icon
  artwork (same 16px viewBox and 1.3 medium stroke) instead of the
  component's inline SVG paths; the exact source path data is kept in
  `view::EYE_PATH` / `view::EYE_OFF_PATH` for a future exact renderer. GPUI
  renders SVGs from assets only.
- Mask runs draw their asterisk characters directly; the browser original
  repaints them as centered tiles through a CSS mask. Copy and assistive
  text semantics are unchanged because the drawn text is the same asterisks.
- `aria-pressed`/`aria-label` have no GPUI 0.2 exposure; the pressed state is
  tracked in the view and the localized label is attached as a tooltip.
- `font-size: 0.875em` resolves against the theme content font size.

## Missing integration hooks (outside this unit's ownership)

- `UserTextRegistry` / `UiConversation` (`dsh-client-ui-conversation`): the
  rule produced by `rule::create_secret_rule` must be registered so user text
  is scanned; the registry/evaluator does not exist in the Rust tree yet.
- The slot registry (`conversation.user.text.node`, keyed, session-scoped):
  `view::SecretText` is the keyed `secret` renderer at priority 100.
- The locale runtime registration of the `secretMask` dictionaries; the
  generated `ui-prelude` catalog does not carry this namespace yet.
- The plugin `apply` disposal contract (registrations leave with the plugin
  fiber) has no Rust composition substrate to attach to yet.

Masking changes only the drawn text; message text, copy actions, and model
input keep the original characters. This presentation does not redact session
storage or tool inputs.
