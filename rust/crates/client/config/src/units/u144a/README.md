# Synced client configuration

English | [中文](README.zh.md)

The module-entry owner retains one `ConfigEntry` per package and applies complete Host projections through `update`. Call `activate` when the plugin is applied and pass its read-only `LiveConfig` to the plugin. Release that activation when teardown begins; retained handles continue to read their last values without receiving updates meant for a replacement. Package lookup continues to belong to the module-entry owner.

Field references are created on first access. A missing field is distinct from an explicit JSON null. Structurally unchanged values keep their snapshot identity; all changed fields are updated before field subscribers run. The Host must withhold secret and non-projectable fields before passing values to this adapter.
