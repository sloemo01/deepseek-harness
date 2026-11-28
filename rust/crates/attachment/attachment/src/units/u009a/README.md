# Migration unit u009a — attachment vocabulary and service seam

Native Rust implementation of `packages/attachment/attachment`.

Implemented behavior:

- Wire-compatible serde shapes for image/file references, prompt parts, upload
  inputs, request-image metadata, and deployment limits.
- Exact stable attachment error-code vocabulary and image-admission subset.
- Canonical base64 enforcement by decode/re-encode round trip, including the
  oracle's empty-file acceptance and empty-image rejection.
- Batch image admission is validate-all-before-write: count, aggregate bytes,
  media type, and every per-image validation complete before ordered commits.
- Stored-image prompt admission counts prior upload bytes against the same
  message batch limits; refusal starts no writes.
- `AttachmentStore` is the narrow asynchronous integration facade implemented
  by storage backends. Default verbatim-file methods preserve the TypeScript
  unsupported-provider failures.
- Exact inward-rounded request-image and long-edge geometry.

Cross-unit contract: `attachment-local` must supply digest calculation,
normalization, persistence, streaming backpressure, and integrity reads behind
`AttachmentStore`; this unit owns only shared admission and vocabulary.
