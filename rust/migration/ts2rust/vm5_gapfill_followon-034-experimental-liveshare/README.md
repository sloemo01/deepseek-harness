# TypeScript-to-Rust migration bundle

Generated deterministically from 4 TypeScript source files.

- `ts2rust-ir.json`: authoritative machine-readable source contract used for this lane.
- `components.generated.jsxmap`: deterministic JSX tree/props map used for the GPUI reconstruction.
- `skeleton-index.json`: inventory and coverage checklist.
- `bundle-manifest.json`: deterministic lane/source manifest.

The mechanically generated `types.generated.rs` and `functions.generated.rs` skeletons were consumed as checklists and removed before commit because production behavior now lives in the owned `u058b` and `u058c` implementation scopes rather than in `todo!` scaffolding.
