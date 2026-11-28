# Native shortcut preferences

`Binding` uses physical key codes. Input adapters supply physical codes and actual modifiers instead of translated characters. Normalize against the receiving platform before matching or presenting the combination. `effective` retains displaced commands for the shortcut editor and identifies conflicts with fixed local actions.

`Preferences` owns one serialized edit stream through its mutable API. The shell supplies `ShortcutStorage` for one settings location; successful writes must replace the complete document atomically. Use the current revision when committing an editor change, and publish the configuration only after the owner accepts it. This configuration is independent of Session storage.
