# Shortcut reference and recorder

The window owns dialog visibility, search, and the focus request counter. Register the fixed menu bindings alongside the editable commands. Pass physical key codes and modifier state to the recorder; the shortcut service supplies normalization and conflict information. Reset capture on focus loss and report an edit only after the relevant key release.

The settings adapter owns platform shortcut suspension while recording, the current revision, failures, mutation calls, and GPUI dialog presentation. Re-evaluate conflicts and the reviewed revision before writing.
