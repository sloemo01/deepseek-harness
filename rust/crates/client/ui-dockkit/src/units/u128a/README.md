# Dock layout and geometry

`Dock` tracks the split tree, tab order, focus, and floating stack without interpreting content IDs; the shell mints IDs and supplies tab content. `Sequencer` publishes only completed intents, including their follow-up empty-pane cleanup, and groups consecutive focus-only intents into one undo step. Use the recorded operations to rebuild a layout from the same initial state.

The shell supplies measured pane, strip, and tab rectangles in logical pixels. The dock helpers resolve drop zones and insertion points without constructing views or minting content IDs. Constrain divider previews with `clamp_sizes` at commit. On release, advance the floating return spring on frame time and snap on the declared deadline or stall; if a user picks it up during the return, use `Rect::unresisted` to retain the drawn position.
