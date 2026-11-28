# Migration unit u011a — message feedback

Native Rust projection and mutation policy: first-creation ordering, session
filtering, deletion folding, verbatim nonblank notes bounded by UTF-8 bytes,
optimistic version conflicts, no-op suppression, replacement versions,
monotonic update timestamps, and idempotent absent deletes. Persistence/live
append ownership remains in the Session adapter.
