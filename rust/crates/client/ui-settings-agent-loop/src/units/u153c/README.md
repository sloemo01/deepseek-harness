# Agent loop settings

The generated crate dispatcher currently only declares unsplit `u153`; add
`u153c` during integration. Provide a `Registry` adapter for the Plugins
`plugins.item` slot, locale namespace `settings.agentLoop`, and
`configForms.get("agent-loop")`. Register the item with id `agent-loop` and
order 30 only while that scope is served. Drop its registration on withdrawal,
and detach the accepted-value subscription at plugin disposal.

Publish the scope snapshot into one controller and redraw on scope or
draft changes. On save, send the single path operation returned by
`begin_save` with its original expected revision; do not include `agents`
or replace the entire settings section. Publish the accepted or recovered
snapshot, then settle through `finish_save`. Call `discard` whenever the
detail form unmounts; the summary has no form and must not disturb drafts.

Implement the `Input` seat using the native single-line settings input.
The existing composer is multiline and implements submit/newline behavior
that does not belong here. The seat must retain focus and selection across
updates, support paste and IME, use the provided id/label/description and
styles, suppress editing when read-only, and hint a numeric soft keyboard
without filtering the draft. Emit `Gesture::Edit` with the full text. The
surrounding detail page owns navigation and scrolling.
