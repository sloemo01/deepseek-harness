# Unit `u004a` — `dsh-api-terminal-controller` (bundle configuration)

This unit's entire assigned input is `packages/api/terminal-controller/tsdown.config.ts` (7 LOC):

```ts
import { clientBundle } from '../../client/tsdown.client.ts'

export default clientBundle(
  import.meta.dirname,
  ['lib/types/index.js'],
  { hostPhase: true },
)
```

## Migration decision

This file is TypeScript *build tooling*, not runtime behavior: it declares that the package's client surface
(`lib/types/index.js`, the public type entry) was bundled with the shared client bundler in the Host compiler
phase. Cargo is the build system of the Rust rewrite; there is no tsdown, no client bundle step, and no artifact
matrix to reproduce. The behaviorally meaningful content — which entries existed and which compiler face they
belonged to — is preserved as documented constants in `mod.rs` so integration agents splitting Host and GPUI
client surfaces can verify coverage against the oracle.

All runtime behavior of the terminal controller (shell discovery, screen model, retention, Remote surface, client
inventory/bindings) is assigned to sibling units `u004b` and `u004c` and is intentionally **not** implemented here.

## Integration points

None owned. Consumers of the crate's public surface should treat `CLIENT_BUNDLE_ENTRIES` as the record of what
the TypeScript web bundle imported from this package.
