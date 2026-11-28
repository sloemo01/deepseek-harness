# Connector account migration

This unit contains the native Rust implementation of `packages/client/ui-connector-account`:

- credential-free wire/display types and exact shared dictionaries;
- the Host-side account registry, including registration validation, ordered coalesced projections, refresh lifecycle, operation routing, success notices, and idempotent withdrawal;
- browser-local operation following, authorization URL validation/de-duplication, link state, completion notices, and disposal races;
- command single-flight behavior and platform-neutral surface projections;
- GPUI section, badge, activation dialog, confirmation dialog, state indicator, and toast adapters.

The network transport and slot-system objects are outside this crate boundary. `client.rs` exposes the exact lifecycle and synchronization behavior behind narrow registry/opener/resolver ports so the GPUI integration can mount it without embedding a browser or duplicating business logic. Modal focus trapping/return and OS accessibility roles depend on that integration layer's GPUI overlay support.
