# Migration unit u005b — local file-backed credentials

Native Rust implementation of `packages/credentials/credentials-local`.

Implemented behavior:

- Explicit config defaulting for `<dshHome>/.credentials.yaml`, watch flag and debounce.
- Versioned document parsing with strict `refs`/`records` validation, duplicate/non-JSON/non-finite rejection, unknown record field rejection, foreign top-level retention, and secret-safe parse diagnostics.
- Exact pre-release flat-layout recognition and text migration.
- Managed file > inherited environment > project `.env` > user `.env` precedence; empty environment values are absent.
- Owner-only permission checks on POSIX, 0600 document writes, atomic same-directory replacement, serialized in-process mutation, and a 30-second cooperative cross-process writer lock.
- Read-modify-write validation, deletion no-ops, safe masked previews, list/describe operations, explicit reload with change publication, and a broadcast event facade for integration.

Known local integration gaps:

- `yaml-rust2` emission preserves all semantic entries including foreign keys but not comments or per-line formatting. The TypeScript implementation edits a comment-preserving YAML CST. A follow-up integration pass should implement line/CST patching without relaxing document validation.
- The watcher backend is not mounted in this unit because filesystem watching belongs to the host integration layer; `reload()` is the exact publication operation a watcher must invoke after its debounce.
- The object-safe `CredentialProvider::modify_record` compatibility method cannot drive a lifetime-bound async closure in Rust. Native consumers use `modify_record_async`, which implements the same serialized read-decide-replace contract.
