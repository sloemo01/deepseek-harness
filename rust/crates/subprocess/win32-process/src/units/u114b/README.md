# Windows process primitives

English | [中文](README.zh.md)

The command-line encoder, environment-block encoder, CRT control-descriptor-table encoder, and `Win32Error` diagnostic shape are portable. On Windows, the unit mirrors the source process operations: ordinary current-token spawns pass the resolved executable separately from the preserved argv entry with the complete child environment; restricted-token spawns inherit the environment because the sandbox mutates its process environment before the call. Job spawns start the child suspended, assign it to a kill-on-close Job Object, and then resume it; new console windows start hidden without changing console inheritance. Every handle marked inheritable reaches the child, matching the source process creation exactly. The piped restricted spawn delivers immediate stdin EOF, and the caller owns pipe draining and can observe the direct exit separately from the job's active-process count.

The inherit bits of caller-supplied handles are temporarily enabled and restored afterwards, with restoration best-effort so cleanup failure never masks the child. Because the port is native, the koffi FFI binding tables and CRT file-descriptor translation layer have no equivalent: callers pass raw OS handles, and `spawnCurrentTokenJobProcess`'s carrier handles arrive directly instead of through `uv_get_osfhandle`.
