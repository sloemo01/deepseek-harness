# Native slot composition

The renderer owns the slot registry and renders its root. Entries declare and authorize child positions, which disappear recursively when their registration ends. The renderer passes only the corresponding owner entry when resolving children; a stale owner cannot dispatch into a later declaration of the same name.

Dispatch returns a scope and ordered entries, with priority shadowing resolved. The renderer supplies the session context and the typed entry payload, runs chain selectors until one matches, and nests higher-order entries outermost first. The registry exposes a revision for invalidation and does not instantiate views, factories, or stores.
