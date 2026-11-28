# Unit `u005b` — `dsh-host-directory-picker-auto`

Rust migration of `packages/host/directory-picker-auto/src/index.ts`, `probe.ts`, and `resolve.ts`
(the whole assigned input of this unit). This is a Host composition plugin — no GPUI surface exists on
this side; the client halves the chooser mounts belong to the Client program and are Loader entries here,
exactly as in the oracle.

## Implemented behavior

- **Backend resolution** (`resolve::resolve_directory_picker_backend`): one pure decision from sampled
  host facts. `native` requires no remote-authority trust, a loopback bind, no SSH launch, and a servable
  display session — assumed on darwin/win32, requiring `DISPLAY`/`WAYLAND_DISPLAY` plus a chooser binary
  on linux, never true elsewhere. Anything ambiguous resolves to `browse`. Blank env exports count as
  unset, matching the oracle verbatim (all `resolve.spec.ts` cases are ported as unit tests).
- **Loopback judgment** (`resolve::is_loopback_host`): local port of the webserver oracle's
  `isLoopbackHost` — 127/8, `::1`, IPv4-mapped forms (`::ffff:127.0.0.1`), zone ids stripped before
  parsing. Rust's `std` parser accepts the mixed dotted-quad tail directly, so the oracle's `withHexTail`
  expansion needs no port.
- **PATH probe** (`probe::can_execute`, `probe::has_linux_chooser_binary`): `access(2)` with `X_OK` on
  Unix (honoring real credentials like `accessSync`), PATH split on the platform delimiter with empty
  segments skipped, probing `zenity` then `kdialog` per directory in order.
- **SSH detection** (`resolve::launched_through_ssh`): non-empty `SSH_CONNECTION`/`SSH_TTY` from the
  inherited process layer only; project/user `.env` values never establish an SSH session.
- **Boot sampling** (`compose::sample_host_facts`): samples every fact exactly once per boot so the
  mounted capability stays stable for the service lifetime. DISPLAY/WAYLAND_DISPLAY/PATH read the
  flattened process environment (as the oracle reads `process.env`); SSH reads only the process layer.
- **Composition** (`compose::apply`): resolves the backend, then mounts backend-then-surface as Loader
  entries in creation order; a fiberless entry fails with the oracle's exact message
  (`directory-picker-auto: failed to load <name>`); a failure part-way unmounts what was created so a
  retry cannot collide with the backend's `directoryPicker` registration. `MountedInteraction::unmount`
  removes entries in reverse order, skips entries tree teardown already removed, captures each fiber's
  disposal before the removal, and joins the teardown after it.
- **Package vocabulary** (`compose::backend_package` / `compose::surface_package`): the fixed
  `@deepseek-ai/dsh-host-directory-picker-{native,browse}` and
  `@deepseek-ai/dsh-client-ui-directory-picker-{native,browse}` specifiers.

## Integration points (cross-lane facades)

- **`facades::DirectoryPickerLoader` / `EntryFiber`** — the vendored cordis Loader
  (`crates/cordis` or a future loader crate). `create` mounts `{ name }` into the in-memory root tree
  and resolves the entry id; `contains`/`fiber`/`remove` mirror the oracle's `store`/`resolve`/`remove`
  reads. `EntryFiber::dispose` must initiate teardown eagerly so the oracle's dispose-then-remove
  ordering holds despite Rust's lazy futures.
- **Launch environment** (`dsh-launch-environment`, unit `u078a`, still a placeholder): bind
  `sample_host_facts`'s `process_layer` argument to the snapshot's process-layer-only lookup
  (`getFrom(name, ['process'])`); when no snapshot exists the oracle falls back to the inherited
  environment, so a flat `std::env::var` lookup is correct then.
- **Webserver** (`dsh-host-webserver`, unit `u007c`, still a placeholder): `sample_host_facts`'s
  `bind_host` is `webServer.host`. The integration pass may replace the local `is_loopback_host` copy
  with the webserver crate's own implementation; the loopback contract is documented on the function.
- **Connection trust** (`dsh-client-connection`): `sample_host_facts`'s `allows_remote_authorities` is
  `connection.allowsRemoteAuthorities`.

The oracle's `inject = ['webServer', 'connection', 'loader']` and the `ctx.effect` lifecycle have no
Rust counterpart yet; the integration pass wires `sample_host_facts` + `apply` into whatever plugin
lifecycle the Rust composition root adopts, using `MountedInteraction::unmount` as the effect disposer.
