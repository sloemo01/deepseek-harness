# DeepSeek Search and Fetch API providers

This unit implements the DeepSeek Search API and Fetch API providers, their shared credential-ordered redirect-rejecting transport, localized picker descriptions, request pacing, response projection, endpoint recovery guidance, billing/target resolution, original-question projection, and provider registration assembly.

`transport.rs` is the oracle-shaped transport. `deepseek_search.rs` and `fetch.rs` are the native providers. `index.rs` contains the platform-neutral plugin composition logic behind narrow authentication, initiator, and web-registry seams. The legacy `CredentialSource`/`WebTransport` API in `search.rs` is preserved for the neighboring server-side-search migration unit.

Integration still owes adapters from the real `deepseekAuth`, agents/session, and web registry services to the narrow seams in `index.rs`; those services belong to other units.
