# Official plugin recommendations

English | [中文](README.zh.md)

The action-card owner implements `Cards` and registers the global Enable verb through `Registrations`. Pass the live root and a logged card ID to every handler. Run reconciliation before any decision, including dismissal. Apply the action-card feature switch to the bundled, model-only `official-plugins` skill. Use `describe` for localized card details.

Implement `Catalog` and `PluginManager` over the profile Plugin Manager. An accepted enable belongs to the Plugin Manager. If reconciliation unloads this consumer, it stops waiting and records `unconfirmed`. A subsequent action checks the installed selection again.
