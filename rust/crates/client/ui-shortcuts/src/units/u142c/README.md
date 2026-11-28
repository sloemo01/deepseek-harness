# Shortcut reference and recorder

The window owns dialog visibility, search, and the focus request counter. Register the fixed menu bindings alongside the editable commands. Pass physical key codes and modifier state to the recorder; the shortcut service supplies normalization and conflict information. Reset capture on focus loss and report an edit only after the relevant key release.

Mount `ReferenceView` in the shell overlay and use `settings_row` to open it. The settings adapter owns platform shortcut suspension, the current snapshot, validation against the effective catalog and reserved keys, and persistence of `Write` events. Supply a platform `KeyResolver` for true physical codes, composition and AltGraph; the GPUI fallback maps logical names and does not have full platform event metadata.
