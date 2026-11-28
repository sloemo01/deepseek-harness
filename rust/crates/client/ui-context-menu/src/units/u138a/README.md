# Context menu resolution

The registry captures ordered contributions and a target at opening. A contribution's registration lifetime controls both pending reads and execution of published actions, even if a contribution with the same name later registers again. Action identity is provider plus submenu path, and selection closes the occurrence before returning an execution to dispatch.

The GPUI adapter owns trigger placement, rendering, subscriptions, deadlines and cancellation. Capture provider names and start each preparation before consulting readiness. Use `read_is_current` to fence pending work; re-read visible actions when a contribution is replaced or disposed. A callback's failure label is available to the adapter after the menu closes.
