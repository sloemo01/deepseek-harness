# Command directory and popup selection

The session adapter keeps a `Directory` and executes each requested `Pull` through `command/list`. A soft refresh keeps the previous snapshot; a session or connection reset drops it. A pull may publish only if its epoch still owns that session. Resolve exact names before passing a localized built-in definition ID from the command catalog.

The composer owns a `Popup` per session and supplies the same grouped text search used by the surrounding UI. Use the returned opening ID to cancel the previous options request on reopen or dismissal. Run selection against the captured context. Only a current successful selection returns the original token for guarded draft consumption and composer focus restoration. No views, command RPC, or draft writes occur inside these models.
