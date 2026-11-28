# Native directory picker

This unit implements both halves of `packages/client/ui-directory-picker-native`:

- the root `apply` is the intentionally inert host-loader seat;
- `client` contains the renderless directory-flow occupant, exact open-edge state machine, local GPUI chooser adapter, and transactional three-slot composition model.

The occupant launches at most one chooser for each rising `open` edge. Re-renders and injected-face identity changes do not relaunch while open; withdrawing `open` re-arms the next edge without aborting an already-open dialog. Settlements are routed to the owner's latest callbacks, and dropping the GPUI entity makes a late answer land nowhere. The view renders GPUI `Empty` because the native operating-system dialog is the entire UI.

`LocalDirectoryPicker` is the native replacement for the Electron preload/main-process bridge: it invokes GPUI's directory-only, single-selection platform prompt and shares one unanswered dialog among concurrent calls. It never retries through the Host after cancellation or failure.

`client::apply` installs the three exact directory-flow holes atomically through the narrow `DirectoryFlowSlots` seam and follows the `directoryPicker/pick` access answer through `AccessComposition`. The actual Rust Cordis `slots`/`remoteAccess` adaptation is an integration hook owned outside this unit.
