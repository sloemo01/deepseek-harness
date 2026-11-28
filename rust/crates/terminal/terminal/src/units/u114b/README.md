# Terminal session runtime

Register the live agent's unique owner identity before spawning sessions and call `dispose_owner` when it is retired. Register a PTY backend with `register_backend` and retain its registration while it accepts new sessions. The backend owns PTY allocation, readiness detection, bounded output, verified signal delivery, and quiescent close. It must settle a cancelled unpublished spawn after cleanup and settle an active send during a successful close.

The runtime reserves owner-local names across setup, publishes only successful sessions, authorizes each operation, and waits for pending setup and session teardown on disposal. It does not supply the platform PTY backend.
