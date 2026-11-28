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
- **Settings** (824×800 at 308,50, `L-27-settings.png`): header `Settings`, `Open configuration file` (outlined small), close ×. Left nav (cells 188×40 at x 320, rows with glyphs, active pill fill; see §12.1): `General`, `Models`, `Plugins`, `Agent presets`, `Remote connection`. Right pane rows separated by hairlines; each row = 14 px label + 12 px tertiary description, control right-aligned.
- **General** rows: Permission (`Workspace Write ⌄`), Language (`English ⌄`), Appearance (three 183×84 cards `Light`/`Dark`/`System` with sun/moon/monitor glyphs, radius 20, selected card gets a 1 px `rgb(173,178,184)` border + fill; see §12.2), Font size (`14` numeric field + `px` + stepper chevron; range 10–22 default 14), Work details (`Detailed`), When to Collapse Work Details (`On completion`), Replies After Collapse (`All replies`), Show coding view (toggle on, black track), Keyboard shortcuts (`Edit shortcuts`), Send behavior while busy (…).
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

## 12. Settings and More: nested panels and visual states [live]

Required parity scope: the More surfaces and every Settings panel, including nested panels and their visual states, not only home/chat. Captures are 1440×900 at DPR 2, light (`S-L-*`, `S-M-*`, `S-N-*`, `S-O-*`) and dark (`S-D-*`). Geometry is CSS px from computed styles.

### 12.1 Settings shell

- Opened from `Account menu` › `Settings` (`⌥ ⌘ ,`). Panel 824×800 at 308,50 in a 1440×900 viewport, radius 28, padding 0. Light fill `rgb(255,255,255)`, shadow `0 0 0 .5px rgba(0,0,0,.16), 0 3px 8px rgba(0,0,0,.04), 0 0 20px rgba(0,0,0,.05)`. Dark fill `rgb(44,44,46)`, first ring `rgba(255,255,255,.2)`. (`S-L-01-settings-general.png`, `S-D-01-settings-general.png`)
- Header: `Settings` title at left; `Open configuration file` small outlined button 151×28 at 931,70 (12/18, pad `0 10px`, radius 8, transparent 1 px border, inset ring `0 0 0 .5px rgba(0,0,0,.12)`); `Close` 28×28 icon button at 1090,70 (radius 8).
- Nav column: five cells `General`, `Models`, `Plugins`, `Agent presets`, `Remote connection`, each 188×40 at x 320, stacked at y 114/158/202/246/290 (4 px gap), pad `9px 16px 9px 12px`, radius 12, 14/22 w400, leading 16 px glyph. Active fill light `rgb(235,238,242)`, dark `rgb(67,69,74)`; inactive transparent.
- Content column starts at x 544 and is 564 wide; it scrolls independently while header and nav stay fixed (`S-L-02-general-scroll1.png`).
- Setting row: pad `16px 0`, 77 px tall for label + description, 69 px for label only; text block has 48 px right padding; label 14 px primary, description 12 px tertiary; control right-aligned; rows separated by 0.5 px hairlines. Setting rows have no hover fill; a hovered Appearance card gets a light gray fill and darker border (`S-L-03-general-row-hover.png`).
- `Esc` closes the topmost layer first (dropdown or nested dialog before Settings).

### 12.2 General panel controls and states

- Exact rows and current values, top to bottom: `Permission` / `Choose the default permission mode for new sessions` → `Workspace Write ⌄`; `Language` → `English ⌄`; `Appearance` → three cards; `Font size` / `Only affects conversation content` → `14` `px`; `Work details` / `Choose how much detail to show for tool calls` → `Detailed ⌄`; `When to Collapse Work Details` / `Choose when to automatically collapse work details` → `On completion ⌄`; `Replies After Collapse` / `Choose which assistant replies stay visible when work details collapse` → `All replies ⌄`; `Show coding view` / `Shows trajectory, code diffs, and all Agent presets` → switch on; `Keyboard shortcuts` / `View and edit available shortcuts and input actions` → `Edit shortcuts`; `Send behavior while busy` / `What Enter and the Send button do while the agent is running; Cmd/Ctrl+Enter uses the other behavior` → `Queue ⌄`; `Performance & usage` / `Choose how much performance and usage information to show` → `Detailed ⌄`; `Personalized recommendations` / `Shows recommendation cards below the answer for what you want from DSH` (+ info glyph) → switch on; `Upload Session Log when using the official model API` / `Help improve DeepSeek models and products.` → switch on; footer text `Current version: 0.2.3-alpha.2`.
- Select triggers are filled ghost buttons (label + chevron, radius 8). Their dropdowns are portalled menus: pad 4, radius 16, the shared menu shadow (light ring `rgba(0,0,0,.04)`, dark ring `rgba(255,255,255,.16)`), items 34 px tall, pad `6px 8px`, radius 12, 13/20; the current value carries a trailing check (`S-L-05-general-select-Workspace_Write.png`, `S-D-05-general-select-Workspace_Write.png`). Menus right-align to the trigger and open below it, flipping above near the bottom edge (`Queue` menu opened at y 517 above its trigger).
- Dropdown contents: Permission `Read Only · Workspace Write · Full access` (menu 147×110); Language eight locales (menu 144×280, `S-L-06-general-select-English.png`); Work details menu 144×144 (three items); When to Collapse menu 144×76 (two items, `On completion` selected); Replies After Collapse menu 144×76 (`All replies` selected); Send behavior menu 144×76 (`Queue` selected).
- Appearance cards: 183×84, pad `20px 32px`, radius 20, glyph above label (14/22). Selected card: 1 px solid `rgb(173,178,184)` border; dark selected fill `rgb(53,54,56)`. Unselected: hairline border, no fill. Selecting `Dark` re-themes the whole app, including the open Settings panel (`S-L-12-appearance-dark-selected.png`).
- Font size: 14 numeric field with `px` suffix and a stacked stepper (two 17×12 arrow buttons `Increase font size` / `Decrease font size`, radius 4, fill `rgba(255,255,255,.75)`); range 10–22 from `theme-settings.ts`.
- Switch: 36×20, pad 2, radius 999. On: light track `rgb(15,17,21)` with white knob, dark track `rgb(249,250,251)` with dark knob. Off: `rgba(0,0,0,.12)`. Keyboard focus draws the 2 px DeepSeek-blue ring around the track (`S-L-11-switch-focus.png`); pointer focus shows no ring.

### 12.3 Keyboard shortcuts editor (nested over Settings)

- Opened by `Edit shortcuts`; stacks a second modal (≈480×600, radius 24) centred over Settings, which stays visible under a second scrim. Header `Keyboard shortcuts` + close ×; full-width search field with leading magnifier, placeholder `Search shortcuts` (`S-L-13-shortcuts-editor.png`, `S-D-13-shortcuts-editor.png`).
- Rows: label left (14 px), keycap group right in a filled rounded chip (`⌥ ⌘ N` style, glyphs separated by thin spaces); rows are ~30 px apart; the list scrolls inside the dialog while the search and footer stay fixed.
- Footer: hairline, then `Restore all defaults` with leading reset glyph in tertiary gray; disabled while nothing is customised.
- Search filters rows live; a clear (⊗) button appears in the field; no match shows `No matching shortcuts` in 12 px tertiary at the top-left of the list area (`S-L-15-shortcuts-search.png`, `S-L-16-shortcuts-search-empty.png`).
- Full row list and keycaps: §6.

### 12.4 Models panel and nested provider forms

- Pane: title `Models`, description `Enter your API keys to use models from the following providers.`; provider card (radius 16, hairline border) `DeepSeek API` + green status dot + `Edit` secondary button 44×28 (12/18, pad `0 10px`, radius 8, 1 px `rgba(0,0,0,.12)` border; hover fill `rgb(241,243,245)`); dashed full-width `+ Add model provider` button below (`S-L-17-models.png`, `S-D-17-models.png`).
- `Edit` expands inline inside the card (no new dialog): inset gray panel with `DeepSeek API` + monospace id `deepseek-official`, `API key` label + `?` help, input placeholder `Leave blank to use env as auth (DEEPSEEK_API_KEY)`, green helper `Env var detected. (DEEPSEEK_API_KEY)`, hairline, collapsed disclosure `› Customized settings`, then `Cancel` (outlined) and `Apply` (black) right-aligned (`S-N-16-models-edit.png`).
- `Add model provider` expands an inline form with a two-segment control `Third-party model provider` (selected white pill) / `Custom model API`, description `Pick OpenAI, Anthropic, Kimi, or another provider from the built-in catalog and enter its API key.`, `Provider` select (first value `amazon-bedrock`), `API key` input placeholder `Leave blank to use env as auth (AWS_BEARER_TOKEN_BEDROCK)`, orange warning helper `Env var not detected. Enter an API key, or configure AWS_BEARER_TOKEN_BEDROCK in your env.`, `› Customized settings`, `Cancel` / `Apply` (`S-N-17-models-add.png`).
- Provider catalog order (exact): amazon-bedrock, ant-ling, anthropic, azure, baseten, cerebras, cloudflare-ai-gateway, cloudflare-workers-ai, deepseek, fireworks, github-copilot, google, google-vertex, groq, huggingface, kimi-coding, meta, minimax, minimax-cn, mistral, moonshotai, moonshotai-cn, nvidia, openai, openai-codex, opencode, opencode-go, openrouter, qwen-token-plan, qwen-token-plan-cn, qwen-token-plan-individual, radius, together, vercel-ai-gateway, xai, xiaomi, xiaomi-token-plan-ams, xiaomi-token-plan-cn, xiaomi-token-plan-sgp, zai, zai-coding-cn.

### 12.5 Settings › Plugins and Agent presets

- `Plugins` nav cell closes Settings and routes the center column to the Plugins page (§12.6) rather than rendering inside the dialog.
- `Agent presets`: intro `Choose the agent’s tools and how it works. Use Standard mode for everyday tasks, or Creator mode to add capabilities to DSH.`; group `Built-in`; cards (radius 16, hairline) with name, `New task default` pill on the default, monospace id right (`standard`, `ptc`, `minimal`, `cordis`), description, footer `Mode details` · `How to use` + document glyph. Card copy matches the mode menu in §3.2 (`S-L-19-presets.png`, `S-D-19-presets.png`).
- `Mode details` / `How to use` open a third-level modal (≈640×600 measured from the DPR 2 screenshot) over Settings: title `Standard mode` + close ×, lead `Choose Standard mode when starting a new task. Describe what you want to accomplish, point to the relevant files, and explain how to check the result.`, two-segment tab control `Mode details` / `How to use` (selected white pill on gray track), body headings `How it works` and `When to choose it` with 14/24 paragraphs; `How to use` shows example task cards such as `Fix a bug` and `Organize project notes` (`S-L-20-preset-mode-details.png`, `S-L-21-preset-how-to-use.png`).
- `Remote connection`: warning `This address cannot be used to sign in from another device; configure a reachable address, such as a LAN address or an already configured public or VPN address.`, `Access address` field with tokenized URL + `Copy link`, `Pairing requests` / `Open this app on the other device and request pairing. Compare the codes before approving.` No screenshot is committed because the field shows the access token.

### 12.6 Plugins page states and detail pages

- List: rounded-square artwork tiles with hairline border. Hovering an experimental row (including its switch) fills the full row width with a light gray rounded background (`S-M-03-switch-hover.png`); built-in row hover: `S-M-01-plugin-row-hover.png`. The info glyph after `Install, enable, and configure plugins` shows a dark tooltip `Configure official plugins, and install, manage, and configure other plugins here.` (`S-M-02-about-plugins-tooltip.png`). Long descriptions truncate to one line with ellipsis. Experimental switches are 36×20, off fill `rgba(0,0,0,.12)`.
- `Add plugin ⌄` split button menu (312 wide, two-line items 312×72, pad `6px 12px`, radius 12, 13/20): `Install a third-party plugin` / `Supports npm packages, Git repositories, and local directories`; `Let the agent create a plugin` / `Enter Creator mode and make your own DSH plugin` (`S-N-15-add-plugin-menu.png`).
- Detail pages replace the list in the center column; top-left breadcrumb `‹ Plugins` (button `Back to plugins`, 12 px tertiary). `Esc` does not navigate back. Layout: artwork tile, title, tertiary description, then sections.
- Built-in detail forms (Save is a gray disabled 59×32 button until a value changes): `Subagent` — `Limits`: `Maximum recursion depth` (ⓘ) `1`, `Subagent parallelism limit` (ⓘ) `8` as two 472×36 inputs; `Model selection`: `Allow agents to choose models for Subagents` switch, helper `Subagents use configured defaults or inherit the parent agent's model. Saved model choices are retained.` (`S-M-04-plugin-Subagent.png`). `Web search and fetch` — `Web search provider` select `Automatic` + helper `Follows the conversation's model: DeepSeek models use DeepSeek server-side search, which has no per-search charge; other models use DeepSeek Search API.` + blue link `Search & Fetch guide`; `Web fetch provider` select `Direct fetch` + helper `Free, and can reach intranet and local addresses. Does not support pages that need JavaScript or sign-in, or PDFs.` (`S-N-01-plugin-Web_search_and_fetch.png`). `Agent loop` — `Parallel tool calls` / `Upper bound on parallel-safe calls running at once within one step.` (`S-N-03-plugin-Agent_loop.png`). `Shell` — `Command timeout (ms)` / `How long one command may run before it is terminated.`; `Output cap per stream (bytes)` / `Output beyond this spills to a temporary file rather than being lost.` (`S-N-05-plugin-Shell.png`).
- Experimental detail pages: enable switch top-right; title + gray version pill `v0.2.3-alpha.2` + blue `Experimental` pill; monospace package name; description; a feature-preview illustration card (≈640×300 from the screenshot, pale blue-gray fill, serif headline); `Components  N total · N off` list where each row has an artwork tile, title, monospace description/id/package lines and trailing `● Off`; footer `Source` / `Code source` `Built in` and `Current version` `0.2.3-alpha.2`. Previews and component counts: `Voice input` — `Speak your thoughts.` / `Local voice transcription`, 4 components (Speech recognition, Local SenseVoice recognition, Speech transcription API, Voice recording) (`S-N-07-plugin-Voice_input.png`, `S-N-08-plugin-Voice_input-scroll.png`); `Custom plugin indexes` — 2 components (Plugin indexes, Plugin discovery) (`S-N-09-plugin-Custom_plugin_indexes.png`); `Auto authorization review` — 1 component (`S-N-11-plugin-Auto_authorization_review.png`); `Change requests & worktrees` — `GitHub, connected to your session` / `Linked pull requests, checks, reviews, and code changes in one place`, 7 components starting Worktree service, Git worktrees, Change requests (`S-N-13-plugin-Change_requests_worktrees.png`).
- `Experimental plugins` › `More ›` opens the same two-item More menu as the sidebar.

### 12.7 More surfaces

- Sidebar `More` row (and the `More` link on the Plugins page, and rightbar `More tools`): menu 288×76 at 12,226, pad 4, radius 16, items 280×34 (pad `6px 8px`, radius 12, 13/20) with leading glyphs: plugin glyph `Browse other plugins`, plus `Create your plugin`. The trigger row keeps its hover fill while open (`S-L-25-sidebar-more.png`, `S-D-25-sidebar-more.png`, `S-L-32-rightbar-more-tools.png`).
- `Browse other plugins` routes to the Plugins page. `Create your plugin` starts a new session in `Creator mode` with the composer pre-filled `Create a DSH plugin with a left sidebar entry.` and a workspace card `Default workspace` / `~/Documents/deepseek-harness/default-workspace` / `Created …` (`S-L-29-create-plugin.png`).
- `Account menu` (bottom-left `… More`, signed out): menu 142×128 at 12,726 opening upward: `Settings ⌥⌘,`, `Feedback`, `Sign in`. `Feedback` opens no in-app dialog in the Web build (no visible change was captured). `Sign in` opens a modal `Waiting for sign in` / `Page did not open automatically? Copy sign-in link, then open it in your browser to finish signing in.` / `Cancel` (`S-L-31-sign-in.png`).
- `View options` (sliders glyph in the `Workspaces` header): menu 247×324 at 12,268 with group labels 12 px tertiary and 30 px rows (pad `4px 8px`, radius 12, 13/20, leading glyphs, trailing checks on selected): Group by `WorkSpace` ✓ · `Workspace Tree` · `In one list`; Order by `Manual` · `Last updated` ✓; Filter sessions `Hide archived` ✓ · `All conversations (show archived)` · `Archived only`; hairline between groups (`S-O-03-view-options.png`).
- Workspace row hover reveals `…` (`Workspace actions for Default workspace`) and `New session in workspace` icon buttons and a disclosure caret replacing the folder glyph (`S-O-01-workspace-row-hover.png`). Workspace actions menu 144 wide: `Rename`, `Show in Finder`, hairline, `Delete workspace` in danger red `rgb(236,19,19)` with red glyph (`S-O-02-workspace-actions.png`).
- `Search sessions` replaces the `Workspaces` header with an inline search field (leading magnifier, trailing clear ×, radius 8, hairline border). Typing filters to a flat result list of title + workspace subtitle (12 px tertiary); no match shows `No matching sessions` (`S-O-04-search-sessions-typed.png`, `S-O-05-search-sessions-empty.png`).

## 13. GPUI implementation checklist

1. Port appendix A verbatim into a `Theme { light, dark }` struct keyed by token name; resolve at load, react to system appearance and Settings › Appearance.
2. Recreate `columns.ts` solving and the three-track frame, drag handles and 150 ms/300 ms transitions; honor reduced motion.
3. Build primitives with the measured geometry (§4.3) and the shadow-ring elevation recipe; hairline = `0.5px` at DPR 2 (1 physical pixel).
4. Ship the sprite glyphs (appendix B) as embedded SVGs, both weights.
5. Load locale dictionaries (appendix C plus the other six locales in the same files) and keep keys identical.
6. Implement the shortcut registry with the profile table in §6 and user rebinding.
7. Verify against the screenshots at 1440×900 light/dark/zh-CN and the four responsive widths.
8. Treat §12 (Settings nested panels, plugin detail pages, More menus, View options, workspace actions, session search) as required parity scope with its own screenshot comparisons.

## 14. Unverified scope

- Assistant streaming, Markdown, code blocks, tool cards, approvals, plan/goal UI, subagent/workflow cards and the Trajectory tab with real data (API key rejected).
- Desktop (Electron) builds on macOS/Windows/Linux, native menus, vibrancy, titlebar.
- Rightbar terminal, browser, file tree and document preview contents; drag-resize measured values; hover colors of every component (only row/menu fills checked).
- Japanese, Spanish, French, German, Russian and Portuguese rendering (copy exists in source, not rendered).
