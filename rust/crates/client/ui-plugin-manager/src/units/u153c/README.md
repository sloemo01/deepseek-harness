# Plugins page contracts and versions

Declare `u153c` in this crate's generated unit dispatcher during integration. The original
scaffold only exposes the unsplit `u153` module; this unit does not own the dispatcher.

- Register the nine root slots from `slots::SLOTS`. Resolve labels using the active
  locale and pass ledger entries in registry order. Retain both subscription
  handles and drop them when the projection is disposed.
- Supply accepted settings and revision-aware writes through `ConfigPageForm`.
  Tab actions route through the existing install/update dialogs and Installed
  details; the page retains the calling tab for back navigation.
- Mount `versions::render_section` only for registry updates. Ensure the check
  when the package changes or the section mounts; the manager owns the check
  cache, Host version order, recheck and update transactions. Feed local
  publication day (`YYYY-MM-DD`) and check time (`HH:MM`). Reset the
  prerelease filter whenever the listed body unmounts (including rechecks).
- Implement `CopyContext` with this unit's version/update dictionaries and the manager's existing localized registry,
  management error and restart formatters. Wrap `render_dialog` using the modal
  host: focus containment/restoration, backdrop and Escape go through the host.
  Reject all close requests while the update is running. The Host, not the
  view, owns removal, installation, rollback and progress sequencing.
- Keep the version-specific accessible action names, expanded state, status
  announcements and keyboard-visible fallback hint when wiring accessibility.
  The shared loading glyph rotates on the 1.5s source cadence but does not
  reproduce the Web breathing stroke or reduced-motion override.
