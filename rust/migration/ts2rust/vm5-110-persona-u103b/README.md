# TypeScript-to-Rust migration bundle

Generated from `1` TypeScript source file(s).

- `types.generated.rs` and `functions.generated.rs`: removed after completion because generated `todo!` skeletons must not remain as implementation artifacts; their authoritative source content remains in `ts2rust-ir.json`.
- `components.generated.jsxmap`: deterministic JSX tree/props map for GPUI reconstruction.
- `skeleton-index.json`: inventory and coverage checklist.

Do not commit these generated files blindly as implementation. Use them as the mechanical starting point, then validate against TypeScript tests/oracles.
