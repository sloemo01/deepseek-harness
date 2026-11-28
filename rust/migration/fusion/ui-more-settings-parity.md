# More and Settings parity requirement

The user explicitly required the migration to explore and clone the **More** and **Settings** areas, including nested settings panels, not only the home and conversation screens.

Implementation and validation agents must treat these surfaces as first-class parity scope:

- Navigate the original Web/Desktop UI through every reachable More and Settings entry point relevant to the assigned package.
- Preserve nested navigation, panel layout, headings, descriptions, controls, icons, localization, hover/focus/active/disabled states, overflow, truncation, scrolling, keyboard behavior, and persistence semantics.
- Do not infer settings behavior from names alone; inspect the original TypeScript implementation and, when possible, the running reference UI.
- Include plugin-provided settings and edge/empty/error states where the original exposes them.

This requirement supplements the pixel-for-pixel and behavior-for-behavior parity contract.
