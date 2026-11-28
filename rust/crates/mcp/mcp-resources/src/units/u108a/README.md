# MCP resources

`McpResourceRuntime` stores connection-owned `McpResourceProvider` implementations in global or agent-owned scope layers. Nearest-scope providers shadow inherited entries, sorted caller-visible names feed the exact MCP resource prompt, and dropping a registration withdraws only that provider. The three shared tools route `resources/list`, `resources/templates/list`, and `resources/read` with opaque cursor and URI parameters; `register_resource_tools` adapts them to a registry while preserving registration order and rollback.

Canonical provider results remain raw JSON. `render_resource_result` returns the single attributed text block used for model history and replaces string-valued `blob` fields with UTF-16 base64-length descriptions so binary payloads remain available only to programmatic callers.
