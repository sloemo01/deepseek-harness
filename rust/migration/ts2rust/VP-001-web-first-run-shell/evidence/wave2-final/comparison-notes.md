# VIS-WEB-001 wave-2 live oracle comparison

## Reproduction before repair

`../wave2-repro/runtime-results.json` and its screenshots were captured before the wave-2 source repair against the same live Host. They reproduced the defect dynamically rather than as a purely static guess:

- the preset roster rendered raw Host ids (`standard`, `ptc`, `minimal`, `cordis`) instead of oracle locale copy (`Standard mode`, `PTC mode`, `Minimal mode`, `Creator mode`) and had no descriptions;
- the empty provider catalog rendered an empty model menu with no oracle empty-state copy;
- permission rows were selectable but `Full access` bypassed the oracle risk acknowledgement dialog;
- the sidebar Add workspace control was visual-only, workspace browsing lacked the add-entry behavior, and the composer only proved endpoint acceptance;
- the narrow measurement was inconclusive/defective because the collapsed data attribute was not emitted: the drawer stayed open with no usable leading reopen path;
- session rows/follow projections and active conversation composition were absent.

The first-wave static comparison in `../comparison-notes.md` had already established close 1440×900 shell geometry, but those live defects meant the surface was not product parity.

## Final live capture

`runtime-results.json` and the PNG files beside this note are a same-Host live pair: the TypeScript/React oracle at `127.0.0.1:3080` and the Rust/WASM shell served by the test-only proxy at `127.0.0.1:47892`. The oracle sign-in onboarding dialog was dismissed through its own Close control before capture. Exact measured 1440×900 matches include:

- workspace chip: x/y/width/height 473.296875/406/167.109375/28 in both;
- composer card: x/y/width/height 469.296875/450/770.390625/52 in both;
- permission trigger: x/y/width/height 521.296875/520/159.25/28 in both;
- model trigger: x/y/width/height 1070.703125/520/108.984375/28 in both;
- hero font `26px/32px/500`, chip font `13px/20px/500`, composer font `14px/24px/400` in both.

The Rust preset chip differs by 2 px in x (`642.40625` vs oracle `644.40625`) while width, height, font, label, and visual placement match. The screenshot pair `oracle-live-first-run.png` / `rust-live-first-run.png` is the primary user-facing artifact.

## Verified runtime behavior in the final capture

- Permission catalog: `Read Only`, `Workspace Write`, `Full access`.
- Choosing `Full access` opens localized risk copy. Confirm starts disabled (`confirmDisabled: true`); after checking the acknowledgement it becomes enabled (`riskConfirmEnabled: false` means the DOM `disabled` property is false), and activation changes the trigger to `Full access`.
- Preset menu rows use localized oracle names and descriptions for `Standard mode`, `PTC mode`, `Minimal mode`, and `Creator mode`.
- Live `session/modelCatalog` returns no provider groups in this backend composition. The Rust menu now exposes the visible empty state `No models available.` rather than a blank popup; this is a backend/provider-availability condition, not hidden by styling.
- Sidebar Add workspace now opens the shared hero picker menu (`expanded: true`, two rows) and the workspace menu lists `Default workspace` and `Add workspace…`; directory browsing reaches `/Users/devin` and lists bounded host entries including `repos` (`directoryError: null`).
- Composer send was accepted by the Host, the editable input cleared, and the button returned disabled after the draft cleared.
- Narrow 700×900 drawer behavior is now dynamic: collapsed `data` state present, sidebar translated to x `-280`, mask opacity `0`; the leading opener exists and clicking it opens the drawer (`collapsed: false`, mask opacity `1`).

## Memory evidence

This measurement is scoped to the browser WebUI heap interactions actually exercised; it is not a whole-app RSS claim. Chrome was launched with `--js-flags=--expose-gc`. The final capture recorded `usedJSHeapSize` 45,698,917 bytes before menu/catalog interaction, 37,626,911 after twenty repeated open/close cycles plus explicit GC, and 37,718,935 after send. The retained heap did not grow across the bounded interaction cycle. Source-level caps are finite but not virtualized: workspaces 256, model rows 256, presets 128, and directory entries 512.

## Remaining non-parity gaps

- The right-sidebar opener and other top-right window/panel controls belong to the externally owned right-sidebar/window integration (WEB-UI-002) and are absent here by ownership boundary.
- Rust still does not render oracle session rows/statuses, search results, session context menus, pin/archive actions, unread/run badges, or transcript follow projections; sidebar rows are simplified blank-session seats.
- `session/create`/`session/prompt` acceptance is verified, but there is no active conversation transition, multiplexed follow stream, transcript projection, or blank-session reuse by explicit existing session id. Workspace switching can create extra blank sessions instead of exact Host reuse semantics.
- Menus are local absolutely positioned popups rather than the oracle portal `Menu` implementation. They do not yet reproduce complete outside-click/Escape/typeahead/keyboard focus lifecycle, submenu behavior, collision fallback, or exact check glyph artwork.
- Workspace directory browse is functional but simplified: no full oracle picker dialog, create-directory flow, cancellation, exact error modal, search, or complete breadcrumb/menu-entry layout.
- Agent-preset introduce animation, busy/disabled semantics, and selection-refusal Toast are still absent; the `agentPresets/select` request shape is inferred from the wire contract and not yet proven by a positive live roster mutation.
- Locale resolution adopts exact/primary-subtag browser and one-time Host preferences, but there is no live `settings/describe` subscription for later Host locale changes.
- Responsive width dragging/persistence, ResizeObserver composer custom properties, exact crossing animation semantics, and full desktop/window-chrome behavior remain incomplete.
