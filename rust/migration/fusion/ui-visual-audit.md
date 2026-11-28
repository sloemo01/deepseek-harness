# DeepSeek Harness reference UI — visual parity audit for the GPUI rewrite

This audit records what the GPUI client must reproduce to match the original DeepSeek Harness (DSH) Web/Desktop client. Every value below was taken from repository source on `master` (the reference implementation) or measured in a live Web session; each section marks its evidence as **[src]** (file read), **[live]** (measured with Playwright computed styles / DOM in Chrome at 1440×900, DPR 2) or **[src+live]** (both agree). Anything not verified is listed under [Unverified scope](#13-unverified-scope).

Generated companions in this directory carry the exhaustive tables: [appendix-a-theme-tokens.md](appendix-a-theme-tokens.md) (all 237 theme custom properties, light/dark, resolved to RGB), [appendix-b-icons-assets.md](appendix-b-icons-assets.md) (all 106 sprite glyphs plus 39 raster/vector/font assets), [appendix-c-ui-copy.md](appendix-c-ui-copy.md) (2,551 English keys with Simplified Chinese counterparts across 53 client locale dictionaries; dictionaries exported under other names, such as the `ui-schedule` task-manager and recommendation copy in `task-manager-locales.ts` / `recommendation-locales.ts`, and onboarding copy, must be read from source). Screenshots live under [screenshots/](screenshots/) (downscaled to 1440 px wide; prefixes: `L` light, `D` dark, `Z` zh-CN, `R` responsive, `C` conversation).

## 1. Evidence setup

- Reference build: `pnpm install` (Node 26.13.1, pnpm 11.28.5) then `pnpm run build:artifacts` (8 gates passed, 383 client artifacts) on `master` for package version `0.2.3-alpha.2`; the UI badge appends the short commit id to that version. [live]
- Launch: `pnpm dsh web --patch apps/web/tests/pin-browse-picker.overlay.yml --no-open`, served on `http://127.0.0.1:3080/?token=…`. Page title is `DSH Local Build`. [live]
- Browser contexts: Chrome headless, `colorScheme` light and dark, locale `en-US` and `zh-CN`, viewports 1440×900, 1024×800, 900×800, 767×800, 480×800. [live]
- The live platform is Web (`html` has no `data-platform='darwin'`), so macOS Desktop vibrancy/titlebar rules are source-only. [live]
- The configured DeepSeek key was rejected by the API (`API key is invalid`, code `AUTH`), so assistant streaming, Markdown rendering and tool cards were not observed live; the failed-turn presentation was. [live]

## 2. Information architecture

### 2.1 Shell frame [src+live]

- `ui-layout` `AppFrame` renders a CSS grid with three columns `sidebar | center | rightbar` and rows `minmax(0,1fr) auto`; at 1440 px with the rightbar closed the computed `grid-template-columns` is `280px 1160px 0px`. [src+live]
- Constants from `packages/client/ui-layout/src/client/columns.ts`: `CENTER_MIN 400`, `SIDEBAR_MIN 264`, `SIDEBAR_MAX 420`, `SIDEBAR_DEFAULT 280`, `SIDEBAR_COLLAPSED 56`, `SIDEBAR_DRAWER_BREAKPOINT 768`, `SIDEBAR_AUTO_COLLAPSE 1024`, `RIGHTBAR_MIN 300`, `RIGHTBAR_MAX_RATIO 0.7`, `RIGHTBAR_DEFAULT_RATIO 0.45`. [src]
- Both column borders are pointer-captured drag handles; updates are rAF-throttled; transitions animate only discrete collapse/expand, never during drag; `prefers-reduced-motion` removes the track transition. [src]
- The frame measures itself with a `ResizeObserver` (rAF throttled), so column solving uses the frame, not the window. [src]
- macOS Desktop only: frame background transparent so window vibrancy reaches the sidebar, center paints `--dsw-alias-bg-base`, `--dsh-frame-top-clearance: 48px`, overlay top `clearance + 20px`, collapsed-sidebar leading-control clearance `160px` (`84px` fullscreen). Windows Desktop: `--dsh-windows-titlebar-height` drives clearance and the center gets a 16 px top-left radius. [src]

### 2.2 Left sidebar (expanded, 280 px) [live]

Top to bottom, x-origin 0 at 1440×900 (see `screenshots/L-11-home.png`):

| Element | Geometry (x,y w×h) | Type / color | Notes |
|---|---|---|---|
| Brand: whale logo + `DSH Local Build` + version pill (`<package version>-<short commit id>`) | 16,24 220×24 (button "New session" — whole brand is a button) | title 13 px; version pill: monospace, white on near-black | Clicking copies the version (`Version copied` toast key). |
| Collapse button | 244,22 28×28, radius 8 | glyph `panel-left-outline`, 16 px, color `rgb(97,102,107)` | Tooltip `Collapse sidebar` with keycaps `⌥ ⌘ B` on Web macOS. |
| `New Session` button | 12,66 256×38, pad 8/12, radius 12, 1 px border | 14/22 w500; light bg `#fff` border `rgba(0,0,0,.12)`; dark bg `rgb(67,69,74)` border `rgba(255,255,255,.16)` | Leading `chat-plus`-style circle-plus glyph, centered label. |
| Panel list (`nav`, gap 2 px) | 8,122 264×100 | rows 258×32 (x 11), pad `5px 7px 5px 9px`, radius 12, 14/22 w400, `rgb(15,17,21)` | Rows: `Plugins`, `Automation tasks` (+ hover-revealed pin action `Unpin Automation tasks from sidebar` 28×28 at x 241), `More` (264×32 at x 8, pad 5/9). Active row bg `--dsw-specific-sidebar-nav-item-active` = `rgb(235,238,242)` light / `rgb(67,69,74)` dark. |
| Section header `Workspaces` | 19,240, 14/20, `rgb(129,133,140)` | — | Hover actions (28×28, radius 8): `Search sessions` (179), `View options` (211), `Add workspace` (243). Search expands an inline input `Search session names`. |
| Workspace row `Default workspace` | 8,268 264×32, pad `0 8px 0 9px`, radius 12, gap 6 | folder glyph tinted blue, label 14/20 | — |
| Session row | indented label x 42 | 14/20; trailing relative time (`now`) in tertiary gray | Selected row uses active fill. |
| Footer `Account menu` (`… More`) | 8,858 264×32, pad 6/9, radius 12, 14/20 | — | Opens account menu. |

Sidebar fill is `--dsw-specific-sidebar-fill` = `rgb(249,250,251)` light / `rgb(27,27,28)` dark, separated from the center by a hairline. [src+live]

### 2.3 Collapsed rail (56 px) and drawer [live]

- Width ≤ 1023 auto-collapses to the 56 px rail (`R-41-width-900.png`, `R-44-sidebar-collapsed.png`): icon buttons 36×36 at x 10, vertical pitch 48 px — `Open sidebar` (whale logo, y 18), `New session` (66), `Plugins` (114), `Automation tasks` (162), `More` (210), `Add workspace` (258), `Search sessions` (306); `Account menu` (`…`) pinned at bottom (y = viewport − 52).
- Below 768 the sidebar becomes an off-canvas drawer (controls at x −264…−36, `R-42-width-767.png`); the center shows a 28×28 `Open sidebar` button top-left and the rightbar toggle top-right.
- Expanding/collapsing: wide content fades/slides and unmounts after `COLLAPSE_SETTLE_MS = 150`; sidebar `width` transitions with `--ds-transition-duration-slow` (0.3 s) and `--ds-ease-in-out` `cubic-bezier(0.4,0,0.2,1)`. [src]

### 2.4 Center: new-session hero [src+live]

- Hero headline `Into the Unknown` (`ui-conversation` key `hero.headline`) 26/32 w500, preceded by the whale logo and followed by a `Preview` pill (monospace 12/18 w500, text `rgb(14,48,116)` on `rgb(228,237,253)`, 1 px border `rgba(38,49,72,.06)`, pad `1px 7px 0`, capsule). Vertically centered with the composer. [live]
- Above the composer, two 28 px ghost dropdowns (13/20 w500, pad 0/8, radius 8): `Choose workspace` → `Default workspace ⌄` and `Standard mode ⌄` (mode glyph). [live]
- Composer card (`WCwCwa_card`): 774×116 at 1440 wide, bg `#fff` / dark `rgb(44,44,46)`, radius 28, pad-top 8, gap 12, shadow `0 0 0 .5px rgba(0,0,0,.1), 0 4px 16px rgba(0,0,0,.03), 0 0 24px rgba(0,0,0,.03)` (dark ring `rgba(255,255,255,.12)`). [live]
- Editor: `contenteditable` 14/24, pad `4px 8px 0 14px`, 52 px min height on the hero, 36 px in an active conversation; placeholder `Describe what you want to build, / commands, @ files or sessions` (hero) and `Message or run a task, / commands, @ files or sessions` (conversation). [live]
- Footer row: `Add files or run commands` 32×32 circle bg `rgb(245,246,247)`; access-mode chip `Workspace Write ⌄` (shield glyph, 28 h); right side model chip `DeepSeek-V4.1-Flash High ⌄` (effort in tertiary gray); `Send message` 32×32 circle, bg `rgb(65,118,230)` with white arrow-up, rendered at reduced opacity when the editor is empty. [live]
- Narrow widths: the access chip collapses to icon-only (`R-43-width-480.png`), the placeholder wraps to two lines, side margins shrink to ~10 px. [live]

### 2.5 Rightbar [live]

- Closed state shows only `Open right sidebar` (28×28 ghost, radius 8, at viewport right − 40, y 11). Opening allocates `RIGHTBAR_DEFAULT_RATIO` of the frame (`L-24-rightbar-newtab.png`).
- Rightbar header: `Start` tab (compass glyph), right-aligned `New tab`, `Split`, `Fullscreen`, `Collapse right sidebar` icon buttons.
- Start page: centered compass illustration then three 290-wide outlined cards: `Workspace files` / `Browse files in this session's workspace` with keycap hint `⌥ ⌘ P`; `New terminal ⌄` / `Run commands in the Session workspace`; `More tools`.
- In a session the rightbar default content is an `Environment` card (12/18 w500 header, `default-workspace · ~/Documents/…` with folder glyph). [live]

### 2.6 Global panels in the center [live]

- **Plugins** (`L-45-plugins-loaded.png`): title `Plugins`, subtitle `Install, enable, and configure plugins` + info glyph; header actions `Refresh` (outlined) and split button `Add plugin | ⌄` (black). Loading skeleton: one full-width bar and four avatar+two-line rows (`L-25-plugins-panel.png`). Sections `Built-in plugin settings` (Subagent, Web search and fetch, Agent loop, Shell — 40 px rounded-square artwork tiles, title + one-line description) and `Experimental plugins` with `More ›` link, `Experimental` blue pills, trailing toggles (Voice input, Custom plugin indexes, Auto authorization review, Change requests & worktrees). Descriptions truncate with ellipsis on one line.
- **Add plugin** dialog: `Add plugin`, `Enter the plugin's package name, GitHub repository address, or local directory path.`, link `Install guide and examples`, `Registry` select `Official npm registry`, warning `Install only plugins you trust: they run with your permissions and can damage DeepSeek Harness or leak your data.`, note on updates, primary `Install`.
- **Automation tasks** (`L-26-automation-panel.png`): title, split `+ New | ⌄` (black), segmented filter `Enabled` (selected pill) `Paused` `Ended` `All`, full-width search `Search automation tasks` (radius 12, leading magnifier), empty illustration + `No active automation tasks` + outlined `New automation task`, then `Recommended` two-column grid of templates (icon tile, title, two-line description, clock + cadence): Daily brief (Weekdays at 9:00), Weekly review (Fridays at 16:00), Issue scan (Weekdays at 10:00), Plugin compatibility check (Daily at 10:00), Topic and paper tracking (Daily at 9:00), Branch and worktree cleanup (Fridays at 17:00), Weather and travel, Weekly workout plan.
- **Create manually** side sheet (`L-48-automation-new.png`): right-docked panel (~380 px) with header `Create manually` + close ×, fields `Automation task name` (placeholder `E.g. Daily reading digest`), `Automation task instruction` (textarea placeholder two lines), grouped card rows `Run in` → `Create a session and reuse it ⌄`, `Linked workspace` → `Default workspace ⌄`; `Run time` group `Repeat Once ⌄`, `Date` (calendar glyph), `Time` (clock glyph), `Time zone UTC-08:00 · Pacific Time (system) ⌄`; footer `Discard` (text) and `Create` (disabled gray until valid).
- **More** (sidebar row) opens a menu: `Browse other plugins`, `Create your plugin`.

### 2.7 Conversation view [live, failed-turn only]

See `C-43-tool-turn.png`.

- Header row (y 10, 30 h): breadcrumb title (14/20 w500, pad 4/8, radius 12, ellipsized) + `Standard mode` mode chip; right `Session panel` (toggle, shows pressed fill), `More actions` (…), `Open right sidebar`.
- Tabs: `Chat` (active, `rgb(65,118,230)`, 2 px blue underline) and `Trajectory` (`rgb(129,133,140)`), 13/16 w500, pad `10px 10px 9px`, then `More conversation views` (…). A hairline spans under the tab row.
- User message: right-aligned bubble bg `rgb(237,243,254)`, radius 20, pad `10px 16px`, text 14/22; hover shows timestamp `17:07` and `Copy`.
- Turn status: section header `Failed` over a hairline, `Injected context` disclosure, then red dot + `This turn failed` (13/20 w600 `rgb(236,19,19)`) + detail (13/20 `rgb(97,102,107)`) + right-aligned code chip `AUTH` (11/16 monospace `rgb(129,133,140)`).
- Composer docks to the bottom of the center column; under it a status line `2 turns 2 steps` (12/20 `rgb(129,133,140)`, leading gauge glyph).
- Session row in the sidebar takes the first message as title (`Reply with a short markdown`) and shows `now`.
- Session actions (`More actions` and row right-click share one menu): `Pin session`, `Rename ⌥⌘G`, `Mark as unread ⇧⌘U`, `Fork session ⇧⌘F`, `Copy Session ID`, `Open in ›`, `Archive session ⌥⌘A` (Web macOS keycaps). [live]

## 3. Menus, popovers, tooltips and dialogs

### 3.1 Shared menu material [src+live]

- Every dropdown is `role=menu`: pad 4, radius 16, shadow light `0 0 0 .5px rgba(0,0,0,.04), 0 3px 8px rgba(0,0,0,.04), 0 0 20px rgba(0,0,0,.05)`, dark ring `rgba(255,255,255,.16)`; fill comes from `--dsw-specific-menu` (macOS fallback `rgba(248,249,250,.94)` / `rgba(48,49,54,.94)`). No border. [live]
- Rich menu items (mode menu): 316×82, pad `6px 8px`, radius 12, title 13/20 + description; hover/keyboard highlight is a filled 12-radius pill; the current item carries a check. [live]
- Menus anchor under the trigger with 4–8 px offset, flip/clamp to viewport, portal to body, close on outside click and `Esc`, `↑/↓` move, `Enter` selects. [src+live]
- Tooltip: bg `rgb(44,44,46)`, text white 13/20, pad `3px 5px 3px 7px`, radius 8, inline keycaps (`⇧ ⌘ B`) as small rounded boxes. [live]

### 3.2 Menu inventory (exact copy) [live]

| Trigger | Items |
|---|---|
| Sidebar `More` | Browse other plugins · Create your plugin |
| `Account menu` | Settings `⌥⌘,` · Feedback · Sign in |
| `View options` | Group by: WorkSpace · Workspace Tree · In one list — Order by: Manual · Last updated — Filter sessions: Hide archived · All conversations (show archived) · Archived only |
| `Choose workspace` | Default workspace · Add workspace… |
| Mode (`Standard mode`) | Standard mode — Work with code, files, and information. Suitable for most tasks, with search, editing, terminal commands, and other tools available as needed. · PTC mode — Includes all Standard mode capabilities. Better suited to tasks that call tools in batches and then filter, organize, deduplicate, count, or summarize the results. · Minimal mode — The agent uses a terminal and image reading, with context compaction. Useful for testing and comparing its basic performance. · Creator mode — Customize DSH through conversation. Let the agent write plugins that add features or UI, or combine tools and prompts to create your own mode. |
| Access mode | Read Only · Workspace Write · Full access |
| Model chip | Model: DeepSeek-V4.1-Flash · Effort: High · Agent teamwork: Off (each a submenu row) |
| `/` or `+` (listbox above composer, 766 wide, items 14/24) | Add: File · Goal (Set or view the goal for a long-running task) · Plan (Enter or leave plan mode) · Feedback (Record feedback about this session) — Commands: Compact (Compact older conversation history) · Permission (Switch the permission preset (sandbox mode + approval policy)) · Model (Select the model for this conversation) · Export (Download this Session log as a ZIP archive) — Skills: dsh-doc … |
| Session row / `More actions` | see §2.7 |

The `/` list shows group headers (12 px tertiary), leading 14 px glyphs, label left and description right-aligned in tertiary gray; in zh-CN the English command alias is shown after the localized label (`压缩 compact`). [live]

### 3.3 Dialogs [live]

- Modal material: bg `#fff`, radius 28 (`--dsw-radius-panel`), shadow `0 0 0 .5px rgba(0,0,0,.16), 0 3px 8px rgba(0,0,0,.04), …`, scrim dims the app to ~`rgba(0,0,0,.25)`.
- **Preview Notice** (first launch, 600×404 at 420,248): title `Preview Notice`, two paragraphs (copy in appendix C, `ui-brand-official`), right-aligned black `Continue` 120×36. Shown once per profile.
- **Settings** (824×800 at 308,50, `L-27-settings.png`): header `Settings`, `Open configuration file` (outlined small), close ×. Left nav (≈144 wide, rows with glyphs, active pill fill): `General`, `Models`, `Plugins`, `Agent presets`, `Remote connection`. Right pane rows separated by hairlines; each row = 14 px label + 12 px tertiary description, control right-aligned.
- **General** rows: Permission (`Workspace Write ⌄`), Language (`English ⌄`), Appearance (three 140×64 cards `Light`/`Dark`/`System` with sun/moon/monitor glyphs, selected card gets 1 px darker border + fill), Font size (`14` numeric field + `px` + stepper chevron; range 10–22 default 14), Work details (`Detailed`), When to Collapse Work Details (`On completion`), Replies After Collapse (`All replies`), Show coding view (toggle on, black track), Keyboard shortcuts (`Edit shortcuts`), Send behavior while busy (…).
- **Models**: `Models`, `Enter your API keys to use models from the following providers.`, provider card `DeepSeek API` + `Edit`, `Add model provider`.
- **Agent presets**: intro `Choose the agent’s tools and how it works. Use Standard mode for everyday tasks, or Creator mode to add capabilities to DSH.`, `Built-in` group with preset cards (name, `New task default` pill, id `standard`/`ptc` in monospace, description, `Mode details`, `How to use`).
- **Remote connection**: warning copy about 127.0.0.1, `Access address` with URL + `Copy link`, `Pairing requests` explanation. (Screenshot withheld because it shows the access token.)
- **Keyboard shortcuts** (stacked on Settings): see §6.

## 4. Visual foundation

### 4.1 Color [src+live]

All semantic colors come from `--dsw-alias-*` / `--dsw-specific-*` tokens set on `body` (light) and `body[data-ds-dark-theme]` (dark); full table in appendix A. Measured anchors: base bg `#fff` / `#151517`; primary label `#0f1115` / `#f9fafb`; secondary label `rgb(97,102,107)`; tertiary `rgb(129,133,140)`; brand/primary `rgb(65,118,230)` (`deepseek-500`); error `rgb(236,19,19)`; user bubble `rgb(237,243,254)`; info pill `rgb(228,237,253)` / `rgb(14,48,116)`; composer dark `rgb(44,44,46)`; sidebar `rgb(249,250,251)` / `rgb(27,27,28)`. Theme source follows `prefers-color-scheme` unless Appearance overrides; `html[data-ds-theme-source]` records the source and `color-scheme` is set inline. [live]

### 4.2 Typography [src+live]

- Text stack `-apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Hiragino Sans GB', 'Microsoft YaHei', 'Helvetica Neue', Helvetica, Arial, sans-serif`; code stack `'SF Mono', 'JetBrains Mono', 'Fira Code', Consolas, 'Liberation Mono', Menlo, Courier, 'PingFang SC', 'Microsoft YaHei'`; brand Montserrat (Light/Regular/Medium WOFF2 in `ui-theme/src/styles`). [src]
- Scale observed: 26/32 w500 hero; 14/22 sidebar rows and message text; 14/20 section rows/labels; 14/24 composer; 13/20 chips, menu titles, tooltips, error text; 13/16 tabs; 12/18–12/20 captions, counters, card headers; 11/16 code chips. Weights used: 400, 500, 600. [live]
- User settings: content font `--dsh-content-font-size` 10–22 (default 14, affects conversation content only), code `--dsh-code-font-size` 10–16 (default 11), terminal `--dsh-terminal-font-size` 10–20 (default 13). [src+live]

### 4.3 Geometry, elevation, hairlines [src+live]

- Radius scale 4/8/12/16/20/28 (`--dsw-radius-xs…panel`): 8 for 28 px icon buttons and tooltips, 12 for rows/menu items/buttons, 16 for menus, 20 for message bubbles, 28 for composer and dialogs, 999 capsules for pills and circular buttons. Rounded corners use `corner-shape: superellipse(1.5)` where supported; circles/capsules use `round`. [src+live]
- Elevated surfaces use shadow rings, never borders (§3.1). Flat separators are hairlines: `--dsh-hairline-width` is published inline on `html` (`0.5px` at DPR 2). [src+live]
- Standard control heights: 28 (ghost icon buttons, chips), 32 (sidebar rows, composer round buttons), 36 (rail buttons, primary dialog buttons), 38 (New Session). Icon glyphs 16 px inside 28 px buttons. [live]

### 4.4 Motion [src]

`--ds-transition-duration` 0.2 s, `-fast` 0.1 s, `-slow` 0.3 s, easing `cubic-bezier(0.4,0,0.2,1)`; sidebar label fade 150 ms; reduced motion disables track and sidebar transitions; reduced transparency swaps glass for opaque fills.

## 5. Icons and assets [src+live]

- 106 product glyphs in `ui-primitives/src/icons/artwork.ts`, each with default size and optional aspect, emitted twice into one hidden sprite (`position:absolute;width:0;height:0;overflow:hidden`, prepended to `body`) as `<symbol id="dsw-icon-<glyph>-<regular|medium>">` with stroke 1 or 1.3. Components draw `<svg><use href="#dsw-icon-panel-left-outline-regular"/></svg>` at 16×16 with `currentColor`. Themes may replace symbols (`ThemeDefinition.icons`) and the sprite rebuilds on `theme/change`. [src+live]
- Plugin artwork tiles (Subagent, Web search, Agent loop, Shell, experimental plugins) are separate multi-color assets owned by each plugin package; the full file list is in appendix B. [src+live]
- GPUI port: embed SVG sources verbatim, generate both stroke weights, render with `svg().path(..).text_color(..)`; keep glyph ids as the lookup key so theme replacement remains possible.

## 6. Keyboard behavior [src+live]

Bindings are per profile (`desktop:macos|windows|linux`, `web:macos|windows|linux`), `primary` = ⌘ on macOS, Ctrl elsewhere; users can rebind in **Keyboard shortcuts**. Web adds ⌥ (or ⇧) to avoid browser conflicts.

| Command id | Label (en) | Desktop | Web (macOS keycaps as shown live) |
|---|---|---|---|
| `shortcuts.open` | Open keyboard shortcuts | primary+/ | ⌘ / |
| `session.new` | New Session | primary+N | ⌥ ⌘ N |
| `sidebar.left.toggle` | Toggle left sidebar | primary+B | ⌥ ⌘ B |
| `session.search` | Search sessions | primary+K | ⌥ ⌘ K |
| `workspace.add` | Add workspace | primary+O | ⌥ ⌘ O |
| `session.rename` | Rename session | primary+alt+G | ⌥ ⌘ G |
| `session.fork` | Fork session | primary+alt+F | ⇧ ⌘ F |
| `session.archive` | Archive session | primary+shift+A | ⌥ ⌘ A |
| `settings.open` | Open settings | primary+, | ⌥ ⌘ , |
| `workspace.openLocal` | Open locally | primary+alt+O | ⇧ ⌘ O |
| `sidebar.right.toggle` | Toggle right sidebar | primary+alt+B | ⇧ ⌘ B |
| `workspace.files` | Workspace files | primary+P | ⌥ ⌘ P |
| `terminal.new` | New terminal | control+` | ⌃ ` |
| `pane.split` | Split | primary+\ | ⌘ \ |
| `pane.fullscreen.toggle` | Toggle panel fullscreen | primary+alt+Enter | ⌥ ⌘ Enter |
| `page.refresh` | Refresh current page | primary+R | unbound on web:macos and web:linux; primary+alt+R on web:windows |
| `browser.new` | New browser tab | primary+T | ⌥ ⌘ T |
| `page.close` | Close current page or window | primary+W | ⌥ ⌘ W (web:macos, web:windows; unbound on web:linux) |
| `session.toggleRead` | Toggle read/unread | primary+shift+U | ⇧ ⌘ U |

Fixed input actions (live list): `⌘ Enter` complementary Queue / Steer action while busy; `@` reference menu; `⇧ Enter` new line; `Enter` send; `/` command menu; `Esc` (twice) stop generating; menus/dialogs: `Esc` close top, `↑ ↓` move, `Enter` select. Focus: keyboard Tab shows a 2 px `rgb(65,118,230)` outline (`--dsw-focus-ring-width`/`-color`); pointer modality suppresses rings on non-editable controls (`L-13-keyboard-focus.png`). [src+live]

## 7. States

- Hover is gated by `@media (hover: hover)`; rows gain the active-neutral fill and reveal trailing actions (pin, section actions). Selected rows keep the fill without hover. [src+live]
- Disabled: primary buttons drop to gray (`Create`) or reduced opacity (`Send message` when empty, `Refresh`/`Add plugin` while plugins load). [live]
- Loading: skeleton rows (Plugins). Empty: illustration + one-line message + outlined CTA (Automation). Error: red dot + bold red title + gray detail + code chip (turn failure). [live]
- Toggles: black track when on (light), gray when off; segmented filters use a filled pill for the selected item. [live]

## 8. Scrolling, overflow, truncation [live]

- Sidebar session titles, breadcrumb titles and plugin descriptions are single-line with ellipsis; the conversation scrolls inside the center column while header, tabs and composer stay fixed; Settings right pane scrolls inside the dialog while its header and left nav stay fixed; Automation panel scrolls the whole center column. Scrollbars use theme scrollbar styles (`ui-theme`). [src+live]

## 9. Responsive behavior [src+live]

| Viewport | Sidebar | Center | Notes |
|---|---|---|---|
| ≥ 1024 | 280 px expanded (drag 264–420) | fills | rightbar ≥ 300 px, ≤ 70 % |
| 768–1023 | 56 px rail (auto-collapse) | fills | rail icons 36×36 |
| < 768 | off-canvas drawer | full width | `Open sidebar` 28×28 top-left; composer access chip icon-only |

Center never shrinks below 400 px; opening the rightbar at small widths is clamped by `CENTER_MIN`. [src]

## 10. Localization [src+live]

Eight locales: en, zh, ja, es, fr, de, ru, pt; browser locale selects the default (zh-CN rendered `DSH 本地构建`, `新会话`, `插件`, `自动化任务`, `更多`, `工作区`, `默认工作区`, hero `探索未至之境` + `预览版`, placeholder `描述你想要构建的内容，/ 调用指令，@ 文件或对话`, access `工作区内修改`; `Z-40-home.png`). Settings › Language overrides it. CJK text uses the PingFang SC / Microsoft YaHei fallbacks in the same stack. English copy is sentence case except legacy rows (`When to Collapse Work Details`, `Replies After Collapse`, `Preview Notice`, `Read Only`). All strings are in appendix C. [live]

## 11. Platform variants (source only)

- Desktop macOS: hidden-inset traffic lights, transparent frame + sidebar glass (`--dsw-specific-sidebar-glass-*`, tint and washes), 48 px top clearance. Windows: custom titlebar height variable, 16 px rounded center corner. Linux: native frame. Desktop shortcut profile (no extra ⌥). [src]

## 12. GPUI implementation checklist

1. Port appendix A verbatim into a `Theme { light, dark }` struct keyed by token name; resolve at load, react to system appearance and Settings › Appearance.
2. Recreate `columns.ts` solving and the three-track frame, drag handles and 150 ms/300 ms transitions; honor reduced motion.
3. Build primitives with the measured geometry (§4.3) and the shadow-ring elevation recipe; hairline = `0.5px` at DPR 2 (1 physical pixel).
4. Ship the sprite glyphs (appendix B) as embedded SVGs, both weights.
5. Load locale dictionaries (appendix C plus the other six locales in the same files) and keep keys identical.
6. Implement the shortcut registry with the profile table in §6 and user rebinding.
7. Verify against the screenshots at 1440×900 light/dark/zh-CN and the four responsive widths.

## 13. Unverified scope

- Assistant streaming, Markdown, code blocks, tool cards, approvals, plan/goal UI, subagent/workflow cards and the Trajectory tab with real data (API key rejected).
- Desktop (Electron) builds on macOS/Windows/Linux, native menus, vibrancy, titlebar.
- Rightbar terminal, browser, file tree and document preview contents; drag-resize measured values; hover colors of every component (only row/menu fills checked).
- Japanese, Spanish, French, German, Russian and Portuguese rendering (copy exists in source, not rendered).
