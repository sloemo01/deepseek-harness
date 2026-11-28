# Session sandbox policy adapter

The session owner appends each mode switch as `sandbox/mode` and supplies the projected override, current working directory and active writable-root registrations as `SessionPolicy`. `SandboxPolicy::resolve` snapshots these facts without consulting the local filesystem; each enforcing host checks physical grants. Only the approval owner supplies `approved_mode`. Untrusted tool arguments are not approval.
