# Composer input triggers

`detect` takes a UTF-8 caret byte offset and the current draft revision. It returns the live slash command or file-mention span for that draft. The composer owns byte-to-editor conversion and rejects stale revisions when applying a selection.

`Menu` tracks the source roster, query generation, candidate groups, and shared pointer and keyboard highlight. The composer starts and cancels source work when the generation changes. Pending groups retain rows for display but cannot be picked until they settle. The menu rejects stale provider results and closes when every remaining group is empty and ready.
