# Account notifications

Drive one controller from the signed-in account lifecycle. End it before changing credentials or connection, dispatch poll and content requests through the authorized account adapter, and drive the timer with the returned delay. The adapter reports returned interactions without retry and must report display only after a frame is presented.

Mount `NoticeStack` in the sidebar and forward visibility, locale, and reduced-motion changes. Drive polling through `update_controller` and keep the Host copy and actions in `CardCopy`. Report `Interaction` events; a CTA opens the app's account settings without dismissing the front card.

The controller retains a presented foreground card until it is dismissed or expires. A stale locale poll does not overwrite displayed copy and requests current-language content after applying its roster.
