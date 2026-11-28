# TypeScript-to-Rust migration bundle

Generated from `4` TypeScript source file(s).

- `ts2rust-ir.json`: authoritative structural and source-text IR used as the implementation checklist.
- `components.generated.jsxmap`: deterministic JSX tree/props map for GPUI reconstruction; this lane has no JSX roots.
- `skeleton-index.json`: inventory and coverage checklist.

The generated `types.generated.rs` and `functions.generated.rs` skeletons were removed after the production implementation was completed in `rust/crates/ptc-runtime/ptc-runtime/src/units/u107b`; uncompleted skeletons are not retained as implementation.
