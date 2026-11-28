# Desktop Host integration

Use one `RequestAdmission` for an authenticated Desktop Host generation. The HTTP request layer keeps its `AdmittedRequest` guard until processing finishes. When admission is closed, it responds with an empty HTTP 503. The control loop runs update-lock replies concurrently with request completion and unlock handling so a superseding command can take effect during a drain.

Implement `DesktopServices` against the running engine. Count running agents, queued inbox work, and jobs that are running or stopping as active work. Count armed reminders for loaded sessions separately for quit inspection. Resolve drag addresses through the owning resource provider.

`read_message` decodes the initial authentication frame. Once the Host publishes readiness, `serve_control` drives correlated requests on the authenticated socket. It retains each drag future by request ID and cancels it on a matching shell cancellation or shutdown. It closes admission before returning. The caller awaits the Host lifecycle and then sends the protocol acknowledgement.
