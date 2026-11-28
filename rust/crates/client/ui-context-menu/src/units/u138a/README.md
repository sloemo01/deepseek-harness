# Context menu resolution

The registry captures ordered contributions and a target at opening. A contribution's registration lifetime controls both pending reads and execution of published actions, even if a contribution with the same name later registers again. Action identity is provider plus submenu path, and selection closes the occurrence before returning an execution to dispatch.

Mount one native `Menu` at the window overlay root and call `show` with the occurrence and its trigger point. Supply slot content, icons and effective shortcut labels through `Renderers`. Capture provider names and start each preparation before consulting readiness. The owner supplies subscriptions, deadlines and cancellation; `Menu::settle` fences stale results. Subscribe to `Execution` for dispatch and feedback; the menu has closed and restored focus before it emits.
