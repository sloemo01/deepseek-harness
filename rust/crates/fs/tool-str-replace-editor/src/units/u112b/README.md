# String replacement editor

Mount one editor per session over the configured filesystem; that filesystem enforces confinement and version-guarded writes. A host can supply `EditorPolicy` to share observation state and map sandbox errors. Session-local undo restores a previous replacement or insertion only when the current filesystem version still matches the edit. It does not remove created files.

The current TypeScript plugin registers `str_replace_editor` and does not expose undo. The native tool keeps that registered name and exposes the requested `undo_edit` extension.
