# JavaScript plugin compatibility decision

User decision: **Hybrid: native Rust core plus a JS compatibility bridge for existing plugins**.

The Rust rewrite must keep the core, product behavior, and all new implementation native Rust. Legacy `cordis.yml` `!!js` evaluation and existing JavaScript plugin execution must be isolated behind the narrowest possible JavaScript compatibility bridge so existing user patches and plugins retain their externally visible behavior. The bridge must not be used for the product UI or as a general implementation shortcut.

Implementation consequences:

- Define the bridge behind a versioned Rust trait/facade owned by the plugin-system migration domain.
- Preserve `cordis.yml` parsing, admission, error, lifecycle, and plugin-resolution behavior exactly where existing configurations depend on JavaScript.
- Prefer the smallest embeddable engine boundary that can reproduce the observed Node-compatible behavior; document any compatibility limits as parity gaps rather than silently changing behavior.
- Keep the GPUI product UI fully native Rust/GPUI with no Electron, browser, WebView, React, or TypeScript runtime.
