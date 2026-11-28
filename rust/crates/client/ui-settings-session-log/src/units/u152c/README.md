# Session Log preference

The workspace scaffold declares `units::u152c`. Create one `UploadPreference`
per client feature lifetime when composing the app. The config-forms adapter subscribes to
`session-log-deepseek`, sends its accepted value/status/writability to
`update_form`, and implements `UploadForm::set_enabled` as the existing
revision-checked `enabled` write. Do not build a second settings store, mutate
optimistically, or issue uploads in this adapter: the Host owns upload policy.

Mount the preference as `settings.general.item` at order 90 only while the
namespace is served. Mount `UploadToast` in viewport-level `shell.overlay`,
with locale/theme globals, the same entity, and the shell's reduced-motion
setting. The shell, not Settings, keeps both entities alive through navigation.

Native switch/alert accessibility still needs integration with the shell's
accessibility primitives. Visual parity has not been measured against the Web
reference.
