# TypeScript-to-Rust migration bundle

Generated from `11` TypeScript source file(s).

- `types.generated.rs` and `functions.generated.rs` were consumed as mechanical checklists and removed because their `todo!` skeletons are not production implementation.
- `components.generated.jsxmap`: deterministic JSX tree/props map for GPUI reconstruction.
- `skeleton-index.json`: inventory and coverage checklist.

Do not commit these generated files blindly as implementation. Use them as the mechanical starting point, then validate against TypeScript tests/oracles.
