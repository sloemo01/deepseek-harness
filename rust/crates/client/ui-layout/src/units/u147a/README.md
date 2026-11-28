# Native frame layout

English | [中文](README.zh.md)

Mount `Shell` with a window-local `Layout` and a `ShellSlots` renderer. Panel additions and removals supply branded `PanelId` values. Select no panel to show Conversation without changing the current Session. The rightbar occupant reports its presentation independently of whether a column track is reserved. The shell responds to viewport changes, drawer dismissal and track resizing; the window owner persists `LayoutChange` widths and binds `ToggleSidebar`. Project the Windows caption inset and the motion/transparency preferences through `ShellChrome`. Window chrome controls, conversation, sidebar contents and overlays remain window-owner contributions.

## UI foundation integration

The window layer consumes the UI theme and primitives facades and passes localized labels to the contributed views. The session and connection layers own authorization, persistence, and transport lifetimes; presentation adapters consume their snapshots and issue their documented operations. Preserve one native GPUI product surface. Existing JavaScript plugins may use only the legacy compatibility boundary, not a browser or WebView renderer.

Unit ownership is the original UI foundation lane in `rust/migration/lanes.json` minus support assignments in `rust/migration/shared-support-assignments.json`. Earlier files in reassigned scopes remain available to their new owners. Package-local READMEs describe their integration points and identify what callers still own.
