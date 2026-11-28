# TypeScript-to-Rust migration bundle

Generated from `3` TypeScript source file(s). `types.generated.rs` and
`functions.generated.rs` were consumed as mechanical checklists and removed
because their `todo!` skeletons are not production implementation.

- `components.generated.jsxmap`: schema-versioned deterministic JSX tree/props/expression map for GPUI or Leptos reconstruction.
- `skeleton-index.json`: inventory and coverage checklist.
- `type-conversion-notes.json`: explicit lossy conversion notes. Unknown types intentionally fall back to `serde_json::Value` rather than fabricated identifiers.

Use the hardened IR as the extraction checklist, then validate against TypeScript tests/oracles.
