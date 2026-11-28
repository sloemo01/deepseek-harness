# Patch execution pipeline

This unit ports the patch planner, read-only preflight simulation, sequential commit executor, and report types from `packages/fs/tool-fs/src/patch`.

The TypeScript implementation depends on four services whose native lanes are still separate: filesystem patch/delete/move provider methods, observation waterfalls, session working-directory resolution, and sandbox denial mapping. This unit exposes narrow seams for those dependencies: `PatchMutationProvider`, `PatchObservationPolicy`, `PatchExecution`, and `SandboxErrorMapper`. Integrators should bridge the complete native services to those seams rather than duplicating patch semantics. `LocalPatchProvider` is the exact host-path implementation for providers exposing the current synchronous `FileSystem` facade.

Reports preserve the oracle's discriminated JSON shape, operation ordering, partial move effects, stable failure remediation, observation publication order, and first-failure/no-rollback commit semantics.
