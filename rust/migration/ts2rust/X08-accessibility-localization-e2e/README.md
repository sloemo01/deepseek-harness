# TypeScript-to-Rust migration bundle

Generated from `4` TypeScript source file(s).

- `types.generated.rs` and `functions.generated.rs` were generated as incomplete review skeletons during extraction and deliberately removed before commit; use `ts2rust-ir.json` as the authoritative body-level extraction rather than committing `todo!` artifacts.
- `components.generated.jsxmap`: schema-versioned deterministic JSX tree/props/expression map for GPUI or Leptos reconstruction.
- `skeleton-index.json`: inventory and coverage checklist.
- `type-conversion-notes.json`: explicit lossy conversion notes. Unknown types intentionally fall back to `serde_json::Value` rather than fabricated identifiers.

Do not commit these generated files blindly as implementation. Use them as the mechanical starting point, then validate against TypeScript tests/oracles.
