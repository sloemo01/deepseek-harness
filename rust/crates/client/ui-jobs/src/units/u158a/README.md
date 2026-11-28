# Unit u158a — `ui-jobs` presentation

Native GPUI port of `JobsSection`, `JobsRunningIndicator`, `jobs-store.ts`,
the `job` dictionaries (`locales.ts`), and the terminal output panel as
`JobsSection` configures `TerminalBlock`, plus the ANSI parsing that panel
depends on (`ui-primitives/ansi.ts`).

## Modules

- `locales_data.rs` — every `job` message in all eight languages, generated
  verbatim from `locales.ts` (keys in English order).
- `copy.rs` — `JobsCopy::t` / `t_with` (`{name}` placeholders), fallback
  active language → English → zh → `job:key`.
- `model.rs` — the wire shapes (`JobView`, `JobStatus`, `ObservedJob`,
  `JobsSnapshot`) and every pure rule of `JobsSection.tsx`/`jobs-store.ts`:
  `is_live`, `is_observable`, `job_detail`, `dot_state` (nonzero exit reads as
  the attention color, `failed` as error), `format_duration` (at most two
  adjacent units, hours widest), the live-first/newest-first `ordered` sort
  with start-order tie-break, the per-session `JobsSectionState` store
  (cleared/settledOpen/unfolded) with its exact action semantics, the
  five-row fold with the holds-back-two-or-more rule, and the kill phases
  (`armed` 3s, `failed` 4s).
- `ansi.rs` — faithful port of `parseAnsiLines`: OSC/non-CSI stripping,
  column-buffer replay of carriage return/backspace/erase-in-line with wide
  and zero-width cells, SGR state folding with attribute closers, canonical
  re-emission, and the theme-token color mapping (`TOKEN_BY_BASIC_RGB`,
  cyan→static blues; 256-palette and truecolor stay literal).
- `style.rs` — geometry from `JobsSection.module.css` and the panel's
  terminal overrides.
- `terminal.rs` — the output panel in the exact configuration the section
  uses: no run-state dot, no line cap, pre-wrap command/output, `$` prompts,
  copy control over the command label with one-second `copied` feedback,
  output scrolling inside the 288px cap, `(no output)` placeholder judged on
  the parsed lines, trailing-terminator line drop. ANSI runs render through
  `StyledText` highlights, so mixed-style lines wrap exactly like the CSS
  inline spans.
- `views.rs` — `JobsSectionView` (roster stream lifecycle, observation
  follows visibility, one-second clock only while live rows exist, two-press
  kill with the pending-until-status-flip rule, settled fold/clear, group
  folds, hover marquee at 30px/s with the 8px reveal threshold, hover-card
  details) and `jobs_running_indicator`.

## Integration contract

- `JobsSectionActions` is the inject facade for the client `jobs` service
  lane: `watch_rows(session) -> stop`, `observe(Some(session), job) -> stop`,
  `kill_job(session, job)` fire-and-forget with the admission verdict
  delivered back through `JobsSectionView::kill_resolved`, and `may_kill`
  (`useAccess('job/kill')`).
- The integrator pushes `JobsSnapshot`s through `JobsSectionView::update` and
  the per-session store state through `set_store`; writes go through the
  store actions mirrored in `JobsSectionState`.
- Local facades documented in place: the hover details card and the fold
  control render natively until the session-panel factory lane lands; the
  120ms chevron transitions apply in one step (GPUI has no transition
  primitive); the marquee's edge-fade masks are approximated by the clip.
- `units/mod.rs` already declares `pub mod u158a;`.
