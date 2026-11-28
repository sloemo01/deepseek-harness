# Platform Shell and Packaging Parity Audit (Fusion Track: platform-packaging-parity)

Implementation-facing audit of the native Desktop shell, lifecycle, update, signing, and packaging surfaces at `gpui-rust-rewrite` (`44b3780c82`) against the Electron/TypeScript oracle (`apps/desktop/`). This audit does not edit original TypeScript or any generated `rust/**/src/units/` directory.

Legend: **[V]** verified by reading the cited TypeScript source, Rust source, or pinned `gpui 0.2.2` crate implementation. **[I]** implementation contract or recommendation for the native Rust/GPUI rewrite.

## 0. Oracle and Current Rust/GPUI Baseline

### 0.1 Oracle files [V]

| Domain | Primary TypeScript / Config Oracle |
|---|---|
| Shell entrypoint, windows, menus, lifecycle | `apps/desktop/src/main.ts`, `apps/desktop/src/windows-layout.ts`, `apps/desktop/src/welcome-window.ts`, `apps/desktop/src/ipc.ts` |
| Windows chrome, popup menubar, materials | `apps/desktop/src/preload-windows.ts`, `apps/desktop/src/preload-menu.ts`, `apps/desktop/renderer/assets/window-material.css` |
| Single instance & deep links | `apps/desktop/src/single-instance.ts`, `apps/desktop/src/main.ts` (lines 1499-1507, 1618-1633) |
| Tray & background notice | `apps/desktop/src/tray.ts`, `apps/desktop/src/background-notice.ts`, `apps/desktop/resources/tray-windows.ico` |
| Updates & mandatory policy | `apps/desktop/src/update-coordinator.ts`, `update-channel.ts`, `update-settings.ts`, `settings-file.ts`, `update-schedule.ts`, `update-window.ts`, `update-attention.ts`, `mandatory-update-window.ts`, `mandatory-update-policy.ts` |
| Host supervision, quit, fatal recovery | `apps/desktop/src/host-process.ts`, `host-protocol.ts`, `quit-confirmation.ts`, `fatal-recovery.ts`, `login-shell-environment.ts`, `paths.ts`, `command-installation.ts`, `microphone-permissions.ts`, `keybindings.ts` |
| Packaging, signing, installer, assets | `apps/desktop/scripts/electron-builder-config.mjs`, `desktop-release-environment.mjs`, `macos-entitlements.plist`, `packaging/README.md`, `windows-signing/README.md`, `installer/{lifecycle,uninstall}.nsh`, `resources/*`, `installer/assets/*`, `installer/locales/*` |

### 0.2 Current Rust/GPUI baseline [V]

- `rust/crates/ui-prelude/src/metrics.rs` (lines 146-157): mirrors main window `DEFAULT_SIZE = (1280.0, 820.0)`, `MIN_SIZE = (520.0, 600.0)`, `TRAFFIC_LIGHT_POSITION = (16.0, 18.0)`, `MAC_LEADING_CLEARANCE = 160.0`, `MAC_LEADING_CLEARANCE_FULLSCREEN = 84.0`, `WINDOWS_TITLEBAR_HEIGHT = 40.0`, `WINDOWS_CAPTION_BUTTON_WIDTH = 46.0`.
- `rust/crates/ui-prelude/src/window.rs`: builds `main_window_options`, `leading_chrome_clearance`, and `windows_caption_controls` using `gpui 0.2.2` `WindowOptions`, `TitlebarOptions`, `WindowBackgroundAppearance`, and `WindowControlArea`.
- `rust/crates/ui-prelude/src/assets.rs`: `DshAssets` serves UI icons (`ICON_ARTWORK` with runtime `IconReplacements`), `FISH_LOGO_SVG`, and 3 Montserrat `.woff2` files via `AssetSource`.
- `rust/apps/dsh-gpui/src/main.rs`: standalone GPUI shell rendering sidebar/conversation/composer with basic keybindings (`secondary-b`, `secondary-n`, `tab`, `shift-tab`, `escape`, `cmd-q`), no host supervision, no single-instance lock, no deep-link handler, no tray, no menus, no close-hides-window policy, no quit confirmation, and no updater.
- Pinned `gpui 0.2.2` platform capabilities verified directly in `~/.cargo/registry/src/.../gpui-0.2.2/src/platform/`:
  - `Window::on_window_should_close` exists (`src/window.rs:4329`).
  - `Platform::hide(&self)` is implemented on macOS (`mac/platform.rs:571`) and Linux (`linux/platform.rs:235`), but is an empty no-op on Windows (`windows/platform.rs:370: fn hide(&self) {}`). There is no per-window `Window::hide()`/`Window::show()` API.
  - `Platform::set_menus` builds native AppKit menus on macOS (`mac/platform.rs:914`), but only stores `OwnedMenu` structs in memory on Windows (`windows/platform.rs:516`) and Linux (`linux/platform.rs:474`).
  - `Platform::on_open_urls` and `Platform::on_reopen` exist on all platforms, but Windows deep links arrive as second-instance process `argv` rather than an OS URL event; macOS delivers `application:openURLs:`.
  - No built-in system tray, Dock bounce (`NSApp requestUserAttention:`), Win32 `FlashWindowEx`, `WM_ENDSESSION` / `NSWorkspaceWillPowerOffNotification` hooks, or macOS `NSVisualEffectView` material/state selector (`sidebar` vs `menu`, `active` vs `followWindow`).

---

## 1. Window Chrome (macOS / Windows / Linux)

### 1.1 Main window contract [V] (`apps/desktop/src/main.ts:264-379, 956-966, 1322-1358`)

| Property | macOS | Windows | Linux (non-release) | Current `ui-prelude` / `dsh-gpui` |
|---|---|---|---|---|
| Initial size / min size | `1280×820`, min `520×600` | `1280×820`, min `520×600` | `1280×820`, min `520×600` | Matches (`metrics.rs:148-149`) |
| Onboarding dynamic min size | `960×600`; if width `< 960`, resize width to `960` | Same | Same | **Missing** |
| Initial `show` | `false` (shown only by `openInitialWindow` / `enterWorkspace`) | `false` | `false` | **Gap**: `window.rs:33` sets `show: true` |
| Titlebar style | `hiddenInset`, traffic lights at `(16, 18)` | `hidden` + `titleBarOverlay` height `40px` | Standard frame | Partial (`window.rs:20-24`) |
| Background & vibrancy | `vibrancy: 'sidebar'`, `visualEffectState: 'active'`, `backgroundColor: '#00000000'` | Opaque `chromeFallbackFill()` (`#1b1b1c` dark / `#f9fafb` light), updates on `nativeTheme` | Standard opaque | **Gap**: GPUI `Blurred` uses generic `NSVisualEffectView`, no `sidebar` material or `active` state |
| macOS minimize/hide backdrop | On `minimize`/`hide`: `setVibrancy(null)` + opaque `#1b1b1c`/`#f9fafb`; on `restore`/`show`: `setVibrancy('sidebar')` + `#00000000` | N/A | N/A | **Missing** (prevents deminiaturize flash) |
| Fullscreen chrome | Emits `windowFullscreen`; hides traffic-light clearance (`160px -> 84px`) | Emits `windowFullscreen`; drops caption clearance | N/A | Partial (`leading_chrome_clearance` exists; live fullscreen observation not wired) |
| Windows caption overlay | N/A | `height: 40`, `color` & `symbolColor` synced live from `--dsw-specific-sidebar-fill` / `--dsw-alias-label-primary` (`preload-windows.ts:22-45`) | N/A | **Gap**: `windows_caption_controls` uses static glyphs (`drag-handle-outline`, `fullscreen-outline`, `close-outline`), does not toggle restore glyph when maximized |
| Windows caption menubar | N/A | Shadow-DOM `Application` + `Edit` buttons at `left: var(--dsh-windows-menu-start, 48px)`, height `28px`, opens native popup menu without stealing editor focus/selection (`preload-menu.ts`) | N/A | **Missing** |
| App ID | `DSH_DESKTOP_APP_ID` from release env | Same | Same | **Gap**: `window.rs:31` hardcodes `"ai.deepseek.harness"` |

### 1.2 Welcome window contract [V] (`apps/desktop/src/welcome-window.ts:16-48`)

- Fixed `600×700` (`useContentSize: true`), centered, `resizable: false`, `maximizable: false`, `fullscreenable: false`, `show: false` until content ready.
- **macOS**: `titleBarStyle: 'hidden'`, `trafficLightPosition: { x: 21, y: 21 }`, `vibrancy: 'menu'`, `visualEffectState: 'active'`, `backgroundColor: '#00000000'`.
- **Windows**: `titleBarStyle: 'hidden'`, `titleBarOverlay: { color: '#00000000', symbolColor: '#0F1115', height: 42 }`, `backgroundMaterial: 'acrylic'`, `backgroundColor: '#00000000'`.
- **Linux**: `backgroundColor: '#FFFFFF'`.
- **Close behavior** (`main.ts:1447-1460`): cancels in-flight sign-in attempt; if `!enteredWorkspace && !recovery.active`, macOS destroys unused main window and stays alive in Dock, while Windows/Linux quit the app.
- **Current Rust status**: **Missing** (`welcome_window_options` and welcome view do not exist yet).

### 1.3 Native adapter requirements for GPUI 0.2.2 [I]

- **macOS**: Use `raw-window-handle` (`AppKitWindowHandle`) to configure `NSVisualEffectView` material (`NSVisualEffectMaterialSidebar` for main window, `NSVisualEffectMaterialMenu` for welcome), `state = NSVisualEffectStateActive`, and `NSWindowDelegate` hooks for `windowWillMiniaturize:` / `windowDidDeminiaturize:` opaque backdrop toggling.
- **Windows**: Keep `WindowControlArea::{Drag, Min, Max, Close}` for `WM_NCHITTEST` (`gpui-0.2.2/src/platform/windows/events.rs:874-877`), swap `Max` glyph between maximize and restore via `window.is_maximized()`, implement the `Application | Edit` caption menu bar at `x = 48px` with native Win32 `TrackPopupMenuEx` (preserving editor focus/selection), and use `ShowWindow(hwnd, SW_HIDE / SW_SHOW)` + `SetForegroundWindow` for hide/restore.
- **Linux**: Explicitly documented as **not a supported Desktop release target** (`apps/desktop/packaging/README.md:100`). Development builds on Linux must qualify X11/Wayland graphics and font dependencies separately without claiming release parity.

---

## 2. Single Instance and Deep Links

### 2.1 Oracle contract [V] (`apps/desktop/src/single-instance.ts`, `main.ts:432, 1395-1399, 1483-1507, 1618`)

- **Lock timing**: `claimDesktopSingleInstance` runs **before** `app.whenReady()`, profile initialization, or opening any storage. A losing second instance quits immediately without touching `$DSH_HOME/profiles/desktop`.
- **Second-instance activation**: Routes to `focusPrimaryWindow()`.
- **Pre-login guard** (`main.ts:1492-1493`): If `window === mainWindow && !enteredWorkspace`, `focusPrimaryWindow()` returns without showing the hidden main window (prevents exposing an unauthenticated workspace).
- **Mandatory update precedence** (`main.ts:1485`): If `isMandatory()` is true, `focusPrimaryWindow()` focuses `mandatoryUI` instead of the workspace.
- **Deep link scheme**: `dsh` registered in `electron-builder-config.mjs:111` (`protocols: [{ name: 'DeepSeek Harness', schemes: ['dsh'] }]`) and dynamically via `app.setAsDefaultProtocolClient('dsh')` when `app.isPackaged || DSH_DESKTOP_DEV_APP === '1'` (`main.ts:1499`).
- **Allowed deep link routes** (`main.ts:1500-1503`): Strictly `dsh://open` and `dsh://open/`. Any other URL is ignored (no arbitrary path/query execution).
- **Post-update focus** (`main.ts:432, 1395-1399`): On Windows, NSIS launches the updated app with `--updated`; `enterWorkspace()` calls `moveTop()` + `focus()` once, unless redirected to Welcome (`main.ts:1477` clears `raiseAfterUpdate`).

### 2.2 Native Rust implementation contract [I]

- **Lock + IPC primitive**:
  - **macOS / Linux**: Advisory lockfile (`flock`) + Unix domain socket under `<userData>/single-instance.sock` (or `$DSH_HOME/profiles/desktop/instance.lock` scoped by app ID/profile). Stale socket recovery: connect-test before unlink.
  - **Windows**: Named kernel mutex (`Local\DeepSeekHarness-<appId-hash>`) + named pipe (`\\.\pipe\DeepSeekHarness-<appId-hash>`) so a second instance forwards its `argv` (including `dsh://...` URLs and `--updated`) to the owner and exits `0`.
- **Deep links**:
  - **macOS**: Declare `CFBundleURLTypes` (`CFBundleURLSchemes = ["dsh"]`) in `Info.plist`; wire `Application::on_open_urls` and `Application::on_reopen` in `dsh-gpui`.
  - **Windows**: Register `HKCU\Software\Classes\dsh\shell\open\command` in NSIS installer (and runtime `setAsDefaultProtocolClient` equivalent); parse `dsh://open` / `dsh://open/` from cold-launch `argv` and warm-launch single-instance pipe payload.
- **Current Rust status**: **Missing** in `rust/apps/dsh-gpui/src/main.rs`.

---

## 3. Tray, Application Menus, and Background Notice

### 3.1 System tray [V] (`apps/desktop/src/tray.ts`, `main.ts:1252-1259`)

- **Platform scope**: **Windows only**. macOS uses the Dock and intentionally ships **no** menu bar tray icon (`electron-builder-config.mjs:163`).
- **Lifecycle**: Created once at startup (present for the whole run, not only while hidden); destroyed in `finishQuit()` and `shellInstallerOwnsQuit` so no ghost tray icon outlives the process.
- **Icon**: Multi-size ICO (`resources/tray-windows.ico` in dev, `<resources>/tray.ico` packaged).
- **Interactions**:
  - Tooltip: `messages.aboutProduct` (`"DeepSeek Harness"`).
  - Left click: `focusPrimaryWindow()`.
  - Context menu: `[openApplication, separator, quitApplication]` where `quitApplication` triggers the same cancellable quit confirmation path as all other quit entries.
  - Locale change: `tray.relabel()` rebuilds tooltip and context menu.
- **Degraded fallback**: Tray creation failure logs a warning and continues; relaunching via single-instance still focuses the hidden window.

### 3.2 One-time background-close notice [V] (`apps/desktop/src/background-notice.ts`, `main.ts:1260-1263, 1338-1347`)

- **Platform scope**: **Windows only** (macOS hides silently on window close per HIG).
- **Marker file**: `<userData>/background-close-confirmed` (empty file). Preserved across updates; deleted on full uninstall (`installer/uninstall.nsh`).
- **Behavior**:
  - First close of main window shows info dialog (`aboutProduct` / `backgroundNoticeBody` / single confirm button `backgroundNoticeConfirm`, `defaultId: 0`, `cancelId: -1`).
  - Only explicit confirmation (`response === 0`) writes the marker and hides the window; cancelling keeps the window open and leaves the marker unwritten.
  - Repeated close requests while prompt is pending coalesce and focus the open prompt.
  - Disposing during shutdown ignores late dialog results.

### 3.3 Application menus [V] (`apps/desktop/src/main.ts:1166-1251, 1277-1309`)

- **macOS native menu bar**:
  - **App menu**: About (`aboutMenu`), Settings… (enabled only when `enteredWorkspace && !isMandatory()`), Check for Updates…, Manage `dsh` Command…, (dev: Reload Page, Restart App & Host), Toggle DevTools, Hide / Hide Others / Show All, Quit DeepSeek Harness (`Cmd+Q`), plus hidden `F12` DevTools item.
  - **File menu**: `shortcuts.fileMenu` (`Close Page or Window`).
  - **Edit menu**: Standard roles plus `Paste and Match Style` bound to `Shift+Command+V` and a hidden alias `Option+Shift+Command+V`, plus Substitutions and Speech submenus.
  - **Window menu**: Standard macOS Window menu.
- **Windows**:
  - Native menu bar is hidden (`windowsDevToolsShortcuts` only); renderer hosts `Application` and `Edit` buttons in the 40px caption that invoke `DESKTOP_IPC.windowsMenu` to open native popup menus at `(round(x * zoom), round(y * zoom))`.
  - `Edit` items dispatch editing key events (`Ctrl+Z/Y/X/C/V/A`, `Delete`) so editor-owned undo stacks receive them.
  - Context menu on editable/selected text localizes `undo/redo/cut/copy/paste/selectAll` on Windows with empty accelerators.

### 3.4 Native Rust implementation contract [I]

- **macOS menus**: Use GPUI `App::set_menus` + `App::on_app_menu_action` for all localized menu items; route `Quit` action through the shell's cancellable quit coordinator instead of calling `cx.quit()` directly.
- **Windows tray + popup menus**: GPUI 0.2.2 provides neither; use `tray-icon` (or direct Win32 `Shell_NotifyIconW`) + `muda` (or `TrackPopupMenuEx`) wired into the GPUI foreground event loop.
- **Current Rust status**: **Missing** (`dsh-gpui` calls `cx.on_action(|_: &Quit, cx| cx.quit())` directly with no menus, no tray, and no background notice).

---

## 4. Updates and Mandatory Policy

### 4.1 Channels and shell settings [V] (`update-channel.ts`, `update-settings.ts`, `settings-file.ts`)

- Valid channels: `'nightly' | 'stable'`. Packaged default lives in manifest `dshDesktopUpdateChannel` (defaults to `'nightly'` if absent; invalid explicit value throws).
- User override lives in `<userData>/desktop/settings.json` (independent of `$DSH_HOME`), preserving unknown keys on read-modify-write and using atomic writes + file locking (`withFileLock` + `writeFileAtomic`).
- Missing file uses packaged default without creating the file. Invalid JSON, invalid structure, or invalid `updates.channel` **suspends ordinary updates** (`phase: 'error', failedOperation: 'configuration'`) and surfaces a reload/reveal-file dialog (`showConfigurationError`).
- Uncertain save failures append JSONL diagnostics to `settings.json.save.jsonl` (mode `0600`).

### 4.2 Coordinator and schedule [V] (`update-coordinator.ts`, `update-schedule.ts`, `update-window.ts`)

- **Explicit user authorization**: `autoDownload = false`, `autoInstallOnAppQuit = false`.
- **State machine**: `phase: 'idle' | 'checking' | 'available' | 'downloading' | 'verifying' | 'installing' | 'ready' | 'error'`.
- **Concurrency & revision safety**:
  - `generation` / `revision` increments on every channel switch so stale download/install confirmations are rejected.
  - Channel switches serialize on `switchTail`, cancel in-flight check/download, persist settings before switching, discard cached target (cleanup failure suspends updates with `configurationFailure = 'cleanup'`), and re-check the new feed.
  - HTTP idle timeout defaults to `DSH_DESKTOP_UPDATE_HTTP_IDLE_TIMEOUT_MS = 60_000`.
- **Polling schedule** (`update-schedule.ts`):
  - Defaults: `DSH_DESKTOP_UPDATE_CHECK_INTERVAL_MS = 600_000` (10m), `DSH_DESKTOP_UPDATE_CHECK_MAX_BACKOFF_MS = 3_600_000` (60m), `DSH_DESKTOP_UPDATE_CHECK_JITTER = 0.2`.
  - Monotonic clock (`performance.now()`), exponential backoff on check failures capped at `maxBackoffMs`, re-triggered on window `focus` and `powerMonitor.on('resume')`.

### 4.3 Task-aware install handoff (`beforeRestart`) [V] (`main.ts:712-765`, `update-window.ts`)

Exact ordered sequence before handing off to the platform installer:
1. Await `commandManager.idle()`, `workspaceRecovery`, and `startup`.
2. Verify `backend.host` is present; call `host.updateTasks('inspect')` (10s deadline).
3. On macOS, if fullscreen, exit fullscreen and wait up to `5_000ms` for `leave-full-screen` (`DesktopUpdatePreparationError('fullscreen-timeout')` on timeout).
4. Show confirmation dialog (ordinary `updateDialog` or `mandatoryUI.confirm`) reflecting `active` task state.
5. Call `host.updateTasks('lock')` (rejects new API requests, drains in-flight). If `stillActive && !active`, abort with `tasks-changed` and unlock.
6. Close embedded Platform view (`platformView.closeAndWait()`) and dispose file-drag leases (`disposeFileDrag()`).
7. Stop Host with `requireCleanStop = true` + `stopOperationReports()`. If exit is unclean or `shutdown-complete` was not acknowledged, abort with `DesktopUpdatePreparationError('stop-failed')` and restart a replacement Host.
8. Drain `operationJournal` (500ms budget), record `install-confirmed`, set `shellInstallerOwnsQuit = true`, and launch installer.

### 4.4 Mandatory policy and background attention [V] (`mandatory-update-window.ts`, `update-attention.ts`)

- Configured via packaged manifest `dshMandatoryUpdatePolicy` (or `DSH_DESKTOP_MANDATORY_UPDATE_CONFIG` in dev).
- When `policy.state.blocking === true`: aborts ordinary dialogs, disables Settings menu item, blocks workspace input, and renders shell-owned modal (`dsh-app://shell/mandatory-update.html` — embedded overlay on Windows, child window on macOS).
- `DesktopUpdateAttention`: once per downloaded version when unfocused, bounces macOS Dock (`informational`), flashes Windows taskbar (`flashFrame(true)`), and posts a silent OS notification whose click returns to confirmation without auto-installing.

### 4.5 Native Rust implementation contract [I]

- Replace `electron-updater` with a native Rust updater crate (`dsh-desktop-updater`) speaking the same generic feed format (`latest-mac.yml`, `latest.yml`, `.blockmap`, SHA-512 verification, semver `>` check, no automatic downgrade) and signature verification:
  - **macOS**: Verify code signature (`codesign --verify --deep --strict` / `SecStaticCodeCheckValidity`) + Team ID on extracted `.app` before atomic swap + relaunch (or Sparkle-equivalent helper).
  - **Windows**: Verify Authenticode signature + expected publisher (`resolveWindowsUpdatePublisher`) on downloaded NSIS `.exe` before launching with `/S` / `--updated` handoff.
- Preserve every state transition, revision guard, `settings.json` schema, and `beforeRestart` step identically.

---

## 5. Startup, Host Supervision, and Shutdown

### 5.1 Startup sequence and environment [V] (`main.ts`, `paths.ts`, `login-shell-environment.ts`, `microphone-permissions.ts`)

1. **Single-instance lock** (`claimDesktopSingleInstance`) before profile/storage access.
2. **Logs & settings**: `app.setAppLogsPath()`, read `settings.json`, prune crash reports, resolve `DesktopPaths` (`$DSH_HOME/profiles/desktop`, `lock`).
3. **POSIX login-shell env probe** (`login-shell-environment.ts`):
   - Runs on macOS/Linux (skipped on Windows) because Dock/Finder launches only inherit `launchd`'s minimal env.
   - Candidates: `userInfo().shell` (from passwd/OD, not `$SHELL`), then `/bin/zsh`, `/bin/bash`, `/bin/sh`.
   - Deadline: `DSH_DESKTOP_LOGIN_SHELL_TIMEOUT_MS = 10_000ms` per candidate; runs in its own process group and is aborted on `will-quit`.
   - Sets `DISABLE_AUTO_UPDATE=true`, `ZSH_TMUX_AUTOSTARTED=true`, `ZSH_TMUX_AUTOSTART=false`.
   - Delimits `env -0` output with `\0_DSH_SHELL_ENV_DELIMITER_\0`.
   - Merge rule: shell wins except probe-session keys (`PWD`, `OLDPWD`, `SHLVL`, `_`, probe vars) and launcher-owned prefixes (`DSH_*`, `ELECTRON_*`).
4. **Host spawn & admission** (`host-process.ts`, `host-protocol.ts`):
   - Protocol generation: `DESKTOP_HOST_PROTOCOL_VERSION = 5`.
   - Control channel messages (strictly validated; invalid event kills child with `SIGTERM`):
     - Child → Parent: `starting { runId: uuid }`, `ready { url: http(s)://127.0.0.1:<port>/, injections }`, `fatal { message, diagnostic? }`, `platform-session`, `shutdown-complete`, `update-tasks { requestId, active, error? }`, `quit-inspection { requestId, activeTasks, scheduledTasks, error? }`, `file-drag-resource { requestId, resource, error? }`, `plugin-operation { record }`.
     - Parent → Child: parent-owned authentication credential (delivered on `starting`, never in `argv`/logs), `shutdown`, `update-tasks { requestId, action: inspect|lock|unlock }`, `quit-inspection { requestId }`, `file-drag-resource { requestId, address }`, `file-drag-cancel { requestId }`.
   - Control deadlines: `update-tasks = 10_000ms`, `quit-inspection = 2_000ms`, `file-drag-resource = 12_000ms`.
5. **Initial window selection** (`openInitialWindow`, `main.ts:1466-1482`):
   - Reads welcome state (`loggedIn`, `hasApiKey`, `themePreference`, `localePreference`).
   - Updates theme + locale cache (`<userData>`), refreshes menus/tray.
   - Shows **Welcome** if `!enteredWorkspace && needsWelcome(...)`, else **Workspace** (`enterWorkspace`).
6. **Microphone permissions** (`microphone-permissions.ts`):
   - Allows audio-only media requests strictly from primary window main frame (`dsh-app://app`).
   - macOS checks `AVCaptureDevice` / `systemPreferences.getMediaAccessStatus('microphone')` and prompts via `askForMediaAccess('microphone')` backed by `NSMicrophoneUsageDescription` + `com.apple.security.device.audio-input`.

### 5.2 Close, quit confirmation, and shutdown [V] (`main.ts:1322-1358, 1511-1557`, `quit-confirmation.ts`, `host-process.ts:379-399`)

- **Main window close**: Hides instead of quitting (`Window::on_window_should_close` returns `false` unless `quitting || shellInstallerOwnsQuit || sessionEnding`).
  - If `updateDialog.isOpen`, focuses the dialog instead of hiding.
  - On macOS fullscreen, exits fullscreen first (`leave-full-screen` → `hide()`) to avoid an empty black Space.
  - On Windows, gates first hide behind `DesktopBackgroundNotice`.
- **Cancellable quit confirmation** (`quit-confirmation.ts`):
  - Bypassed when `skipQuitConfirmation` (crash recovery exit/restart, dev restart), `shellInstallerOwnsQuit`, or `sessionEnding`.
  - `sessionEnding`: set by Windows `session-end` (`WM_ENDSESSION`, **not** `WM_QUERYENDSESSION`); on macOS set by `powerMonitor.on('shutdown')` (`NSWorkspaceWillPowerOffNotification`) and cleared on next window `focus` or `show` in case another app cancelled logout.
  - Calls `host.inspectQuit()` (2s deadline). If no Host is ready or `{ activeTasks: false, scheduledTasks: false }`, quits silently. On timeout/error (`'unknown'`), warns with `quitActiveTasks`.
  - Button order: `[Quit, Cancel]` (`defaultId: 0, cancelId: 1`) — macOS renders index 0 on the right, Windows renders index 0 on the left.
  - Windows task dialog passes the multi-size `tray.ico` as main icon to avoid GDI downscaling of the 1024px PNG.
  - Repeated quit requests coalesce onto the open confirmation; macOS calls `app.focus({ steal: true })`.
- **Graceful teardown (`finishQuit` + `DesktopHostProcess.stop`)**:
  - Disposes `quitConfirmation`, `backgroundNotice`, `tray`, account watcher, windows (hide immediately), `updateSchedule`, `updateDialog`, `mandatoryUI`.
  - Sends `{ type: 'shutdown' }` to Host child: waits **10,000ms** for graceful exit → sends `SIGTERM` and waits **5,000ms** → sends `SIGKILL` and waits **5,000ms**.
  - Drains `operationJournal` (500ms) and `operationReportJob` (500ms) concurrently; disposes `platformView` and `fileDrag`.
  - On Windows, requires Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) containment so descendant processes are reaped on forced termination.

### 5.3 Fatal recovery and CLI command management [V] (`fatal-recovery.ts`, `command-installation.ts`)

- **Fatal recovery**: Deduplicated to first fatal failure; persists crash report to platform logs dir (`~/Library/Logs/<name>` on macOS) with `CRASH_REPORT_WAIT_MS = 1_000ms` wait, `1200`-char / `8`-line detail budget, `EADDRINUSE` dedicated message/buttons, optional "Disable third-party plugins, back up profile patch, and restart", and "Get diagnostic report" reveal-in-file-manager action.
- **CLI command management (`Manage dsh Command…`)**: Available on macOS (only when `app.isInApplicationsFolder()`) and Windows. Uses SHA-256 entry fingerprints + `.dsh-desktop-command.json` receipt (`schemaVersion: 1`) + reversible `.dsh-command-backup-<uuid>` so user-owned `dsh` binaries are never silently overwritten.

---

## 6. Signing, Packaging, and Assets

### 6.1 Release identity and artifact matrix [V] (`electron-builder-config.mjs`, `desktop-release-environment.mjs`, `packaging/README.md`)

| Target | Supported? | Artifacts | Artifact Naming |
|---|---|---|---|
| `mac-arm64` | Yes | `.dmg` (`ULMO` LZMA), signed `-update.zip` (when signed), `latest-mac.yml`, `.blockmap` | `deepseek-harness-${version}-${os}-${arch}${suffix}.${ext}` |
| `mac-x64` | Yes | Same | Same |
| `win-x64` | Yes | NSIS `.exe`, `latest.yml`, `.blockmap` | Same |
| `linux` | **No** (explicitly unsupported release target, `packaging/README.md:100`) | AppImage entry in builder config only | Not published |

- **App ID**: Required reverse-DNS `DSH_DESKTOP_APP_ID` (`^[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+$`), stored in manifest `dshDesktopAppId`.
- **Versioning**: Production uses exact `dsh` version; test appends `.YYYYMMDD.<index>` (or `-test.YYYYMMDD.<index>` for stable base); CI `build-number` appends `.YYYYMMDD.<run>.<attempt>`. Records `dshBuildCommit` and `dshBuildDirty`.
- **Local/unsigned branding**: Unsigned builds show localized **DSH Local Build** label; signed builds (including test and unnotarized) keep **DeepSeek Harness** official branding.

### 6.2 macOS signing, entitlements, and bundle metadata [V]

- **Bundle `Info.plist` requirements** (`electron-builder-config.mjs:111, 166-173`):
  - `CFBundleIdentifier`: `DSH_DESKTOP_APP_ID`
  - `CFBundleDisplayName` / `CFBundleName`: `DeepSeek Harness`
  - `LSApplicationCategoryType`: `public.app-category.developer-tools`
  - `CFBundleLocalizations`: `['en', 'zh_CN', 'ja', 'es', 'fr', 'de', 'ru', 'pt']` (8 locales)
  - `CFBundleURLTypes`: scheme `dsh`
  - `NSMicrophoneUsageDescription`: `"DeepSeek Harness uses your microphone to transcribe speech into message drafts."`
- **Entitlements** (`apps/desktop/scripts/macos-entitlements.plist`):
  - `com.apple.security.device.audio-input = true` (required for voice input).
  - `com.apple.security.cs.allow-jit`, `allow-unsigned-executable-memory`, `disable-library-validation` (currently required for Electron/V8 and external native addons; in the hybrid Rust + JS plugin bridge architecture, keep only what the JS bridge runtime actually requires, and verify hardened runtime compatibility).
- **Signing & notarization**:
  - Production CI: Developer ID Application (`DSH_DESKTOP_MACOS_SIGNING_IDENTITY` without prefix, 10-char `DSH_DESKTOP_MACOS_TEAM_ID`), hardened runtime, sign nested helpers (`dsh` child binary, CUA macOS helper, `rg`, LibreOffice kit if bundled) inside-out before signing `.app`, then sign/notarize/staple `.dmg` and verify `codesign` + `spctl`.
  - Local developer builds (per user preference): sign with a local certificate rather than ad-hoc `-` when building locally without an Apple Developer ID (no notarization).

### 6.3 Windows signing and NSIS installer [V] (`electron-builder-config.mjs:247-272`, `windows-signing/README.md`, `installer/*.nsh`)

- **NSIS semantics**:
  - `oneClick: false`, `perMachine: false`, `allowElevation: false`, `allowToChangeInstallationDirectory: false`, `differentialPackage: true`.
  - Custom native UI DLL (`window-frame.dll`) with 600×600 DPI-scaled frameless installer window, light/dark theme (`brand-2x.png` / `brand-dark-2x.png`), 8 installer locales (`de_DE`, `en_US`, `es_ES`, `fr_FR`, `ja_JP`, `pt_BR`, `ru_RU`, `zh_CN`).
  - Launches updated app with `--updated` (`lifecycle.nsh:38`).
  - Uninstaller (`uninstall.nsh`): removes app payload and Electron/shell `userData` (including `background-close-confirmed`) and updater downloads, but **never touches `$DSH_HOME`**, refuses unsafe roots and reparse points, and checks `InstallLocation` ownership before removing registry/userData.
- **Signing**: SHA-256 Authenticode via hardware EV token (`DSH_DESKTOP_WINDOWS_CER_FILE`, `SIGNTOOL`, `KEY_CONTAINER`, `TOKEN_PIN`), signature caching, credential scrubbing from build subprocesses, and signing `window-frame.dll` + all `.exe`/`.dll` binaries + NSIS bootstrapper.

### 6.4 Assets and font inventory delta [V] (`rust/migration/asset-inventory.json`, `rust/crates/ui-prelude/src/assets.rs`)

`asset-inventory.json` catalogs **3,608** files (92 SVG, 16 PNG, 9 WebP, 3 WOFF2, 1 ICO, 1 ICNS, 278 CSS, 2,598 JSON, 477 YAML, 133 TS), including **43** files under `apps/desktop/`.

| Asset Group | Oracle Files | Current `DshAssets` (`ui-prelude`) | Parity Gap |
|---|---|---|---|
| UI icons & fish logo | `ui-primitives/src/icons/artwork.ts`, `ui-theme/src/client/icon-sprite.ts` | Embedded in `ICON_ARTWORK` + `FISH_LOGO_SVG` | Covered (verify multicolor/stroke SVGs under `gpui::svg()`) |
| Brand fonts | `packages/client/ui-theme/src/styles/montserrat-{light,regular,medium}.woff2` | Embedded as raw `.woff2` bytes in `BRAND_FONTS` | **High risk [V]**: `assets.rs:14-27` passes raw `.woff2` to `TextSystem::add_fonts`; CoreText/DirectWrite/`zed-font-kit` require TTF/OTF (init currently swallows errors at `lib.rs:41-44`). Convert or ship TTF/OTF! |
| Desktop app & tray icons | `apps/desktop/resources/{icon,icon-macos,icon-windows}.{png,svg}`, `tray-windows.ico` | **Not embedded / not wired** | Missing bundle icon pipeline (`.icns` for macOS, `.ico` resource embedding via `winres` for Windows, `tray.ico` runtime load) |
| Shell renderer assets | `apps/desktop/renderer/assets/welcome-brand.svg`, `apps/desktop/renderer/update-close.svg` | **Not embedded** | Needed for native Welcome and Update dialogs |
| Windows installer assets | `apps/desktop/installer/assets/{brand,brand-2x,brand-dark,brand-dark-2x,uninstaller-sidebar}.png` | **Not wired** | Keep in native NSIS packaging pipeline |
| KaTeX & plugin artwork | `apps/web/katex-fonts.ts`, official plugin SVG/PNG/WebP artwork | **Not embedded** | Required for math rendering and plugin catalog parity |

---

## 7. Prioritized Gaps and Validation Harness

### 7.1 Highest-priority native shell gaps to close [I]

1. **Startup gating & Host supervision**: `dsh-gpui` must acquire single-instance lock, spawn/supervise the Rust Host child with protocol v5 + parent-owned cookie admission + POSIX login-shell env probe, and keep main window `show: false` until `openInitialWindow()` picks Welcome vs Workspace.
2. **Close/Quit lifecycle**: Wire `Window::on_window_should_close` (hide instead of quit, macOS fullscreen exit before hide, Windows `DesktopBackgroundNotice`), cancellable `DesktopQuitConfirmation` (2s `inspectQuit`), OS session-end bypass (`WM_ENDSESSION` / `NSWorkspaceWillPowerOffNotification`), and 10s→SIGTERM→5s→SIGKILL→5s teardown.
3. **Platform chrome adapters**: Add macOS `NSVisualEffectView` (`sidebar` / `menu`, `active`, minimize/hide opaque fallback), Windows `ShowWindow(SW_HIDE/SW_SHOW)`, maximize/restore caption glyph sync, Windows `Application | Edit` caption popup menubar, onboarding `960×600` min-size enforcement, and Welcome `600×700` window.
4. **Windows tray + macOS native menus**: Implement `DesktopTray` (`tray.ico`) on Windows and localized `App::set_menus` (including `Shift+Cmd+V` Paste and Match Style) on macOS.
5. **Deep links (`dsh://open`)**: Implement single-instance `argv` forwarding on Windows and `on_open_urls`/`on_reopen` + `CFBundleURLTypes` on macOS.
6. **Native updater + mandatory policy**: Implement `dsh-desktop-updater` with `settings.json` channel override, `DesktopUpdateSchedule`, task-aware `beforeRestart` handoff, and mandatory policy modal/attention.
7. **Font & bundle asset parity**: Fix `BRAND_FONTS` WOFF2→TTF/OTF loading, bundle macOS `.icns`/`.app`/`Info.plist`/entitlements and Windows `.ico`/NSIS/Authenticode resources, and drop Electron/Node/Vite runtime payloads from the Desktop bundle (retaining only the scoped JS plugin compatibility bridge).

### 7.2 Automated validation harness

The runnable validation harness lives under `rust/migration/validation/`:
- `rust/migration/validation/README.md`: verification matrix and usage instructions.
- `rust/migration/validation/platform-packaging-harness/`: zero-dependency Rust verifier (`cargo test` and `cargo run -- --json`) that validates the live repository oracle (assets, binary magic headers, `ui-prelude` window metrics vs TS constants, `Info.plist`/entitlements/installer locale coverage, host protocol constants) and tracks open parity gaps in `dsh-gpui` and `ui-prelude`.
