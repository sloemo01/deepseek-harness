# Native startup surface

Seed the startup roster before activation and drive its states from the native loader. The progress arc counts each activated entry once; audit at loader quiescence. A failed optional plugin leaves its siblings usable, while any inactive required entry in the roster blocks startup. Use the GPUI boot view before theme-dependent features become available and provide localized loading and failure copy.

The application can mount `ShellMount` as the GPUI window root. Begin an attempt with the loader roster, send its entry-state events against the returned attempt, and finish at loader quiescence with the assembled native view and initial focus. A completed optional audit passes diagnostics back to the caller without blocking the view swap. The application owns loader activation and appearance inputs. The boot view has not been visually compared to the original boot page.
