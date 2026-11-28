# Native MCP tool loading

Pass an initialized `ToolClient` to `Manager::mount` and explicitly unmount it when its configuration is removed. The trait owns paginated listings, cancellable calls, an incrementing revision for list-change notifications, and transport cleanup. Implementations may serve multiple concurrent requests. The adapter in `client.rs` is the only code that depends on the support-owned stdio client. The manager publishes one generation at a time, updates it on tool-list notifications, and removes it from the tool view after disconnect. A listing failure leaves the previous generation visible; a public name conflict rejects the new generation without partial registrations.

The composition root supplies occupied non-MCP names and a stable `AgentId` for its scoped tool view. Reassemble that view after a loader executes, and call `release_agent` on agent disposal. Tools return canonical values through the shared tool interface; `McpTool` can also project generic tool cards without a UI dependency.

## Known Limitations and Deferred Work

Profile reconciliation, reconnect/backoff, authorization, HTTP transport, legacy SDK discovery negotiation, credential redaction, and a durable image attachment/model admission service are not connected here.
