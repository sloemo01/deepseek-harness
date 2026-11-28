# Migration unit u007a — credentials seam

Native Rust implementation of `packages/credentials/credentials`.

Implemented: exact reference and record-key grammars, API-key whitespace and
printable-ASCII transport validation, lossless credential-record serde shapes,
safe descriptor/enumeration types, and the asynchronous `CredentialProvider`
capability seam with serialized read-modify-write semantics.

Cross-unit contract: the Cordis/integration owner must fan out
`credentials/reference-updated` and `credentials/record-updated` after durable
commits with contained listener failures. This unit intentionally does not own
event dispatch. `credentials-local` implements storage, locking, precedence,
and hot reload behind `CredentialProvider`.
