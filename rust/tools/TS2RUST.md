# TypeScript-to-Rust conversion pipeline

Use this pipeline for every remaining migration lane instead of manually navigating the TypeScript tree.

1. Build a lane bundle:
   ```sh
   python3 rust/tools/ts2rust_bundle.py \
     --assignments <assignment-json> \
     --lane <lane-name> \
     --repo-root <full-deepseek-harness-checkout> \
     --tools-root <rewrite-checkout> \
     --out <lane-worktree>/rust/migration/ts2rust/<lane-name>
   ```
2. Treat `ts2rust-ir.json` as the authoritative machine-readable source contract. It preserves imports, exports, interfaces, type aliases, enums, classes, function signatures and bodies, variable initializers, and JSX trees.
3. Start from `types.generated.rs` and `functions.generated.rs` mechanically, then complete exact semantics from the IR. Do not retype APIs from memory. Review branded types, nullability, async streams, class lifecycle/disposal, and serde representation manually because TypeScript types do not map one-to-one to Rust.
4. For UI, use `components.generated.jsxmap` as the required render-tree/props oracle. Translate JSX structure into GPUI view composition one node at a time, then apply exact CSS/locale/assets from the source package.
5. Extract behavior fixtures from existing TypeScript tests and compare Rust output against them. Pure functions should have near-mechanical parity; UI and process orchestration require behavioral validation.
6. Delete generated skeleton files or keep them outside production sources. Production code should be the completed Rust implementation, not `todo!` scaffolding.

The pipeline is intentionally deterministic. It does not pretend TypeScript/React can be fully automatic-converted to Rust/GPUI; it removes blind navigation and manual transcription errors, while keeping semantic conversion and validation explicit.
