# Remote directory browser

Use `Browser` for the two-column selection, navigation, and stale listing fences. The adapter cancels superseded reads, debounces typed previews, and drives slow-scan and parent-wait timers. A submitted navigation can display the target before its parent read returns, then upgrade to the two-column view; typed previews wait for both legs. Use the Host listing's paths rather than resolving them against the GPUI process filesystem.

The workspace owner adopts the returned target. The GPUI adapter still owns the dialog, folder creation, selection callbacks, scrolling, and focus.
