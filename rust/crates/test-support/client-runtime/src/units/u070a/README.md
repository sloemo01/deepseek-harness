# Unit `u070a` — `dsh-test-support-client-runtime` (bundle configuration)

This unit's entire assigned input is `packages/test-support/client-runtime/tsdown.config.ts` (6 LOC):

```ts
import { clientLibrary } from '../../client/tsdown.client.ts'

export default clientLibrary(
  import.meta.dirname,
  ['lib/types/index.js'],
)
```

## Migration decision

This file is TypeScript *build tooling*, not runtime behavior: it declares that the package's Node library surface
(`lib/types/index.js`) was emitted by the shared client-library preset during the Client build face. Cargo is the
build system of the Rust rewrite; there is no tsdown, no Client-face bundling step, and no artifact matrix to
reproduce. The behaviorally meaningful content — which entry existed and which build face owned it — is preserved
as documented constants in `mod.rs` so integration agents can verify coverage against the oracle.

All runtime behavior of the client test runtime is assigned to sibling units and is intentionally **not**
implemented here.

## Integration points

None owned. Consumers of the crate's public surface should treat `CLIENT_LIBRARY_ENTRIES` as the record of what
the TypeScript package emitted through its client-library build.
