# Migration unit u010c — anonymous user id

Native Rust implementation of `packages/identity/anonymous-user-id`: random
UUID v4 scoped to `$DSH_HOME` or `~/.dsh`, persisted as the bare first line of
`.anonymous-user-id`, memoized per resolved file path, convergent under
exclusive-create races, resilient to corrupt files, and best-effort when the
home is unwritable.
