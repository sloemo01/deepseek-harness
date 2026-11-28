# TypeScript-to-Rust migration bundle

Generated from `9` TypeScript source file(s).

- `types.generated.rs`: mechanically translated interfaces/enums/type aliases; review variance, nullability, branded types, and exact serde representation before use.
- `functions.generated.rs`: exact function signatures with `todo!` bodies; translate bodies from the IR, not from memory.
- `components.generated.jsxmap`: deterministic JSX tree/props map for GPUI reconstruction.
- `skeleton-index.json`: inventory and coverage checklist.

Do not commit these generated files blindly as implementation. Use them as the mechanical starting point, then validate against TypeScript tests/oracles.

`types.generated.rs` and `functions.generated.rs` were consumed as implementation checklists and removed before the final lane commit so no `todo!` skeleton remains as an artifact.
