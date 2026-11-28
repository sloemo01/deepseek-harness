# TypeScript-to-Rust migration bundle

Generated from `24` TypeScript source file(s).

- `ts2rust-ir.json`: authoritative TypeScript structure and source extraction.
- `components.generated.jsxmap`: deterministic JSX tree/props map for GPUI reconstruction; this lane contains no JSX roots.
- `skeleton-index.json`: inventory and coverage checklist.

The mechanical `types.generated.rs` and `functions.generated.rs` skeletons were consumed during implementation and removed rather than committed as incomplete production code. The native implementation lives in `rust/apps/desktop-publisher/src/units/u017a`.
