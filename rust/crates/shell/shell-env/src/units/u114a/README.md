# Shell environment

The host supplies launch-time home settings to `resolve_home` and passes the resolved directory to `ShellEnvironment::new`. For each call it supplies the live session and profile facts; supply a Node executable only when the host provides a standalone Node runtime. Retain contributor registrations for their effect lifetime.

Collect before resolving the shell request, then apply the trusted overlay with `apply_managed_environment`. Use a subprocess-scrubbed ambient base; the registry does not read or pass through ambient credentials.
