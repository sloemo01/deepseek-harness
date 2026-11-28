# MCP resources

Register a connection-owned `ResourceProvider` alongside the server's tool client when it advertises resource support, and keep the returned registration until disconnect. A provider forwards the request method and params on its live MCP connection with the caller's cancellation token. The resource tools are scoped to the provided agent identity. Canonical results are raw JSON; render them with `render_resource_result` so binary content does not enter model history.
