# TypeScript-to-Rust conversion pipeline

Use this pipeline for every migration lane instead of manually navigating or retyping the TypeScript tree.

1. Build a lane bundle:
   ```sh
   python3 rust/tools/ts2rust_bundle.py \
     --assignments <assignment-json> \
     --lane <lane-name> \
     --repo-root <full-deepseek-harness-checkout> \
     --tools-root <rewrite-checkout> \
     --out <lane-worktree>/rust/migration/ts2rust/<lane-name>
   ```
2. Treat `ts2rust-ir.json` as the authoritative machine-readable source contract. It is deterministic for identical inputs and preserves imports, exports, interfaces, type aliases, enums, classes, function signatures and bodies, arrow/function-expression initializers, object-literal callables, variable initializers, parse diagnostics, and structured JSX trees. JSX expressions retain exact source text and expose lowered conditional, logical, parenthesized, and `.map` render control flow, including callback parameters and structured block statements. Function-valued expressions such as event handlers expose parameters, bodies, and structured block statements through `callable`; JSX text nodes retain exact `rawText` beside the normalized display convenience.
3. Start from `types.generated.rs` and `functions.generated.rs` mechanically, then complete exact semantics from the IR. Do not retype APIs from memory. Review branded types, nullability, async streams, class lifecycle/disposal, generics, object unions, and serde representation manually because TypeScript types do not map one-to-one to Rust.
4. `type-conversion-notes.json` is mandatory review input. Unknown or advanced TypeScript types intentionally become `serde_json::Value` with an explicit loss note; the pipeline must not fabricate plausible but corrupt Rust identifiers. Every note needs a deliberate Rust model, a validated reason for dropping it, or a fixture proving the fallback is correct.
5. For UI, use `components.generated.jsxmap` as the required render-tree/props oracle. It is schema-versioned JSON and includes ordered props plus nested JSX discovered inside expressions and attribute initializers. Root trees carry source positions, enclosing function chains, and control-flow ancestors so independently returned or callback-owned JSX islands remain attached to their component/control context. Use the lowered `control` fields as the authoritative positions for conditional rendering, logical short-circuit rendering, parenthesized expressions, and list `.map` bodies rather than re-parsing raw TypeScript; an expression with `control` or `callable` intentionally has an empty flat `jsx` inventory so the same node is not rendered twice. Translate JSX structure into GPUI or Leptos view composition one node at a time, then apply exact CSS/locale/assets/event behavior from the source package.
6. Treat `styles.generated.json` and `style-token-map.generated.json` as mandatory UI conversion inputs. The style artifact preserves each assigned stylesheet byte-for-byte and indexes classes, rules, custom properties, theme selectors, state pseudo-classes, visual properties, at-rules, and CSS functions. The token map joins JSX `className`/`style`/measurement attributes and CSS-module references back to those rules; do not hand-approximate missing spacing, color, typography, overflow, border, shadow, z-index, focus, hover, responsive, or positioning behavior.
7. Use `fixtures.generated.json` as the lane's oracle-test inventory. Convert executable TypeScript tests into Rust behavior fixtures where possible; transliterate pure cases and explicitly mark process/UI cases requiring behavioral validation. A missing oracle fixture is a validation risk, not permission to skip behavior.
8. Delete generated skeleton files or keep them outside production sources. Production code should be the completed Rust implementation, not `todo!` scaffolding.

The pipeline is intentionally deterministic. It does not pretend TypeScript/React can be fully automatic-converted to Rust/GPUI/Leptos; it removes blind navigation and manual transcription errors, while keeping semantic conversion and validation explicit.
