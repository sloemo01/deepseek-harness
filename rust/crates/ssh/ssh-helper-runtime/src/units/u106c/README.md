# SSH helper and transport

English | [中文](README.zh.md)

Inject a transport tied to one authenticated SSH connection. The transport owns host verification, request and response framing and bounds, process preparation, stream attachment, cancellation, remote process ownership, and confirmed teardown. Its synchronous methods must be safe on blocking workers and must not depend on their caller's Tokio scheduler making progress on the same thread.

The native helper entry selector accepts private launch markers supplied by the composition root. Do not forward those markers to child processes. The helper needs concrete entrypoints and an SSH transport adapter; this crate does not start a network connection or launch an unconfined local process as a fallback.
