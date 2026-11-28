# Tool execution adapter

`Tool` exposes one model-facing schema, one canonical output schema and one asynchronous body. The core tool registry owns dispatch, call IDs, argument and result validation, approval, deadlines, and durable events. It constructs `ToolContext` with the execution directory and the caller's cancellation token, and preserves `ToolError` name and code when recording a failed body. A provider observes the token and settles only after its owned work ends; the dispatcher does not race cancellation against the body and discard the body future.
