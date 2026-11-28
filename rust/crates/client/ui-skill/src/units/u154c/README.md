# Native skill UI (u154c)

This unit owns the `/` skill source, sent-message slash references, skill tool
row, and the eight localized skill dictionaries. It does not own a standalone
More/Settings panel: plugin management and preset changes affect this unit via
catalog invalidation. The Node host entry was empty; no JS runtime is used here.

## Assembly contract

- The generated crate index exposes this directory as `units::u154c`.
- Implement `SkillRegistry` on the application registry: set up the
  `skill` dictionary using `DICTIONARIES` / `KEYS`, the lazy UserText rule
  `next_reference` at order 20, the `skill` tool row at
  `tool.call.toolview`, the `skill` node at `conversation.user.text.node`
  with priority 100, and the `/` input source at order 2. Store the returned
  `Registration` in the client plugin scope; it owns effect teardown.
- Forward `agent-preset/selected` to `preset_selected`; forward
  `plugin-manager/changed` and `connection/reset` to `invalidate_all`.
  Scope birth calls `warm`; draft decoration reads/subscribes to `lexicon`.
  The composer owns empty/pending/error presentation and command adjudication.
- `SkillHost::retain_skill_catalog` must require an already retained Session,
  holding it under the `skillCatalog` source. Lease destruction drops that
  reference, including during aborted history waits. `list_skills` calls the
  root Remote `skills/list` with exactly `{sessionId}`, and dropping the
  future must abort the in-flight request. Map result failures to its original
  code/message. Spawn on the main-thread executor without synchronous polling.
- Adapt `rank_names` to the shared Rust text search (the oracle is
  `TextSearchIndex(catalog, entry => ({ fuzzy: [entry.name] }))`, including
  multilingual folding, fuzzy tiers, and stable ties). Adapt `open_file` to
  `fileAddressFor(sessionId, capturedCwd, path)` and the same right sidebar
  the file reference source opens. No action targets the current tab implicitly.
- The sent-text owner passes its confirmed name facts and original UTF-16
  coordinates, mounts the chip at the host baseline in line flow, and supplies
  the selection predicate, focus identity, and a callback to `open_sent` for
  that Session. Non-interactive previews pass no action. The shell must install
  `DshAssets`, active theme/locale, and input modality globals.
- The tool owner keeps one `SkillRow` entity per keyed call, supplies both
  started and settled slices, and supplies the trajectory Inspect action when
  present. Format non-text result blocks with the generic tool-row indent-2
  JSON formatter before passing `StructuredJson` (including original key
  order). The owner handles generic dispatch for unpaired history and binds
  localized status/disclosure accessibility metadata from `RowModel`.
  Pass native reduced-motion and hover capabilities to `set_environment`.

## Verification boundaries

The shard does not mount in the product until the assembly adapters above
exist. The native shimmer moves one timed tint over the title, separator and
summary, but it does not apply the browser mask per glyph. The native text
engine owns wrapping and ellipsis, the shared scrollbar owns thumb geometry,
and native focus/tooltip presentation replaces the browser primitives. The
interactive chip uses GPUI underline rather than the browser's dotted
underline. The instructions title is uppercase but does not reproduce the
CSS letter spacing, and Inspect uses GPUI hover/focus visibility without the
CSS fade. These details and the inline baseline need an assembled light/dark
capture before claiming pixel parity.
