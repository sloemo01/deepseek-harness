# Remote directory browser

Mount `DirectoryDialog` in the dialog slot and supply Host listings by subscribing to `Request` and settling its ticket. The adapter cancels superseded reads. The dialog debounces typed previews and drives slow-scan and parent-wait timers. A submitted navigation can display the target before its parent read returns, then upgrade to the two-column view; typed previews wait for both legs. Use the Host listing's paths rather than resolving them against the GPUI process filesystem.

The workspace owner adopts the target from `Selection::Open`, reports its busy state, and dismisses on successful adoption. Folder creation is driven through the nested create dialog: the adapter performs the host create described by `Creation` and settles it through `settle_created` with the created path or the failure text (prefer the host `rpcError` business message via `failure_text`); success re-lists the creation target and selects the new folder's row.
