//! Migration unit `u081a`: the all-human-messages model provider for session
//! titles, ported from
//! `packages/experimental/session-title-all-prompts-llm/src/index.ts`.
//!
//! The oracle is a cordis function plugin exporting `name`, `inject`
//! (`['sessionTitle', 'llm', 'sessions']`), a schemastery `Config`, and
//! `apply`, which registers one `SessionTitleProvider` whose `automatic` mode
//! is `'all-prompts'`. This unit reproduces the externally visible behavior:
//!
//! - [`config`]: exact validation of the required execution controls
//!   (`maxInputBytes`, `maxOutputTokens`, `timeoutMs`, paired
//!   `provider`/`model`) plus this provider's `targetWords` /
//!   `targetCjkCharacters` title-length targets, including oracle error
//!   strings and validation order.
//! - [`prompt`]: verbatim model-visible system prompt (with and without the
//!   `currentTitle` stability rules) and the JSON-framed user input.
//! - [`output`]: title extraction from model output — first non-empty line,
//!   whole-line asterisk-emphasis unwrapping with the oracle's backtracking
//!   semantics, finish-kind rejection, and normalization.
//! - [`normalize`]: cross-lane facade mirroring `dsh-session-title`'s title
//!   sanitization (unit `u037c`).
//! - [`types`]: cross-lane facade types mirroring the session-title and
//!   session-title-llm contracts (units `u037c` / `u027c`).
//! - [`provider`]: the provider's `generate` flow and registration shape.
//!
//! Cross-lane dependencies (`executeSessionTitleLlm`, the session-title
//! service registration surface) are still placeholder units in neighboring
//! crates; the narrow seams they must satisfy are defined and documented in
//! [`types`] and [`provider::SessionTitleLlmExecutor`].

pub mod config;
pub mod normalize;
pub mod output;
pub mod prompt;
pub mod provider;
pub mod types;
