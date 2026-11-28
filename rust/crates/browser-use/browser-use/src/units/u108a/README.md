# Browser use provider contract

English | [中文](README.zh.md)

The registry reserves a single named provider, independent of the provider's operations. The provider keeps the registration until it stops admitting calls and its work and resource cleanup settle. Launch and attachment policy, browser ownership, and session routing belong to the provider.

`DriverTool` takes the provider's tool name, description, and JSON Schemas, validates each call and successful result, and delegates card projection without rewriting provider metadata. The bridge passes cancellation to the driver and waits for settlement; cancellation does not undo an action that already reached the browser. This package installs no tools or browser connection by default.
