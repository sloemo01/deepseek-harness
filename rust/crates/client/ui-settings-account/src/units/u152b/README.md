# Native Account UI contribution

`AccountUi` is a GPUI entity shared across the settings section, sidebar launcher,
notification row, model sign-in step, quota notice, and desktop overlay. It
contains no credentials, HTTP client, persistence file, WebView, or JavaScript.

## Shell wiring

- The branch's generated `src/units/mod.rs` declares only `u152`. Integration
  must declare `u152b` and retain an entity per shell. Observe the entity and
  render its regions using `Entity::update` during the shell render, with
  `render_shell_overlay` at the root. Keep native titlebar widgets above the
  overlay. Use `overlay_blocks_shell` for shell input/shortcut isolation and
  `OnboardingVisible`/`OnboardingWindowActive` for work-area and window sizing
  policy (including the 960 px minimum only while the introduction is active).
  Feed the actual Settings-open edge, wide/collapsed mode, shortcut label,
  locale, and reduced-motion preference. Initialize the shared theme, input
  modality, and `DshAssets`.
- Mount the Account section and launcher contributions only for the account
  watch grant. Subscribe to `Command` once. Translate account state, sanitized
  profile/balance results, and the shared no-referrer avatar load into
  `set_snapshot`. Reset stale snapshots and command replies on loss of the
  grant. The account owner must ignore retired requests and report every
  start, cancellation, running-task query, and sign-out result to `settle`.
  Confirmed running/idle impact maps to `SignOutImpact`; failures are unknown.
  The Account service opens the external authorization target when starting.
  For explicit browser and clipboard actions, replace the URL's `theme` search
  parameter with the requested light/dark value without dropping other fields.
  Call `clipboard_result` with the original attempt and URL. Revalidate
  `AvatarFailed` against the current picture generation.
- Open Settings or the Account section using the existing shell, and sample
  feedback metadata at click time through the host's existing contact action.
  Call `set_model_onboarding` when the sign-in step claims or releases the
  model-credential flow. Route `UseApiKey` to that step's API-key choice or
  the standalone `deepseek-official` editor; complete the step on
  `CompleteModelOnboarding`.
- Forward live account-required and expiry events to `notify_account`; don't
  replay them from snapshots. Supply the account notification extension with
  `set_notifications` and wire its settings action to
  `open_account_settings`. Route only `ACCOUNT_QUOTA` notices to
  `set_quota`, and balance the quota owner's retain/release operations with
  `HoldQuota`/`ReleaseQuota`. Call `deactivate` before dropping the shell
  while subscriptions are still live.
- Desktop onboarding's persistence owner supplies `set_onboarding`. It owns
  durable step/choice drafts, queued writes and rollback, captured funded mode,
  credential detection, API-key bypass, and completion's preference writes
  before the done marker. The UI sends only step/purpose/process edits,
  complete, skip, and retry. Forward `Track` events to optional desktop
  analytics, using popup names for popup events.
- Provide a single **native** Platform destination service for Usage and Top Up.
  `OpenPlatform` establishes a generation; `PlatformBounds` supplies the
  first measured content rectangle and subsequent changes; respond through
  `platform_status`. `ClosePlatform` retires only that generation. Do not
  embed the old Chromium child or pass a credential to the UI. Without a
  Platform service, settings links open externally and the quota notice uses
  the fallback toast. After a returned top-up, wait for any running refresh
  before re-reading; Settings and quota request `RefreshAccount` (including
  extension refresh and picture retry), while onboarding requests
  `RefreshDetails` (profile and balances only). Superseded, retried,
  and unmounted pages do not trigger these reads.

## Validation boundary

The scaffold's package check cannot compile an unregistered unit. Build
`dsh-ui-prelude`, then compile this module as a standalone Rust test crate
against its workspace-built `rlib` to test the actual changed code without
editing generated modules. The shell and services still need to be integrated
to verify live account flows and pixel comparisons.
