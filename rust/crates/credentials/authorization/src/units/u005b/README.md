# Migration unit u005b — authorization seam

Native Rust implementation of `packages/credentials/authorization`.

Implemented: exact wire vocabulary for notices/prompts/entries/outcomes, stable
failure taxonomy, flow registration/disposal, non-empty method validation,
one-attempt-per-key exclusion, cancellation before/during attempts, commit
protection after a flow enters writeback, contained notice rendering, declined
prompt classification, post-run commit confirmation, and cancellation tokens in
place of JS `AbortSignal`s.

Integration contracts:

- Cordis owns the externally visible `authorization/settled` event fan-out;
  this implementation keeps settlement errors local because the native event
  bus belongs to another lane.
- A flow must commit through `AuthorizationSession::commit` in Rust. The TS
  oracle additionally observes direct credential-store writes through the
  `credentials/record-updated` event; when that event bus is integrated the
  service can admit those writes without changing this trait.
