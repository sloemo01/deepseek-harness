# Official plugin recommendation cards

The generated crate dispatcher currently declares unsplit `u153`. Add
`u153c` at integration and wire its `Registry` adapter to the native locale
and action card registries. Retain the locale handle and cache for the plugin
lifetime, and the body handle only while `pluginNavigation` is available to
the current peer. The action kind is `enable_official_plugin`.

The frame supplies the Session/card identities, proposal title/details and
latest recorded decision. Keep one `Card` per mounted frame and observe the
shared `Catalog` entity so another card's lookup can repaint cached text.
On mount and phase changes, call the recommendation remote's
`describe(sessionId, cardId)`; drop replies after unmount and pass the
generation to `finish_lookup`. Notify the cache and card after an accepted
reply. Preserve typed refusal reasons; only the transport's missing answer
maps to `None`. Route Details to `pluginNavigation.openBundle(name)` and
actions using the frame's `act("enable" | "dismiss")`, after
`begin_action` admits them. Render recorded decisions independently from
action replies; failed or lost operations may already have committed.

The frame owns the fallback and card border. Its native accessibility adapter
still needs to expose the details label (`detailsFor` with the displayed
title), description relation, loading and status/alert announcements.
