//! Migration unit `u043c`: the session-snapshot suite logic (`suite.ts`) and
//! workspace state capture (`workspace.ts`) ported from
//! `packages/test-support/session-snapshot`.
//!
//! Cross-lane facades (documented in each module):
//! - [`normalize`]: the `normalize.ts` / `seq-ranges.ts` surface suite logic consumes.
//! - [`session_files`]: the `session-files.ts` filename vocabulary and the
//!   `identity.ts` typed identity redaction.
//!
//! When the owning lanes land their crate APIs these facades should be
//! replaced by them; each is an exact port, not an approximation.

pub mod jsjson;
pub mod normalize;
pub mod session_files;
pub mod suite;
pub mod workspace;
