# Creator recommendation

Validate proposal and decision data at the action-card adapter. Use a separate form for each card, translate copy through the creationRecommendations namespace, and persist the shared notice preference under the existing key. The GPUI editor enforces the Custom field's UTF-16 limit. Dispatch the returned command through the action-card Host route; only the replayed decision advances the lifecycle.

Use `CreatorCard` as the body for a validated proposal. Subscribe to `Command` and settle the matching request, and subscribe to `Preference` to dismiss the notice across cards. Body registration and Host command delivery remain with the action-card composition owner.
