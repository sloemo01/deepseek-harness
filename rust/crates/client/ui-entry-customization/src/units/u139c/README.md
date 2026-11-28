# More-menu entries

The sidebar and conversation owners supply their current entries; the right-sidebar guide only contributes footer actions. Render `menu_content` inside the owning More menu with live plugin navigation availability and the sidebar icon renderer. Owners that can retain GPUI focus handles should use `menu_content_with_focus`, which preserves the source rows' keyboard focus-within pin/check exchange. Route selections through `select` with a `MenuHost`; it closes the menu before dispatch and pinning is always `onPinnedChange(id, true)`.

`plugin` is the native plugin body behind narrow shell traits: it registers the exact locale namespace, tracks optional Plugins navigation presence, contributes one `entry-customization` registration to each region slot, emits analytics before footer actions, and prepares the localized unsent Creator draft with `whenDraftExists: 'append'`. `host_apply` is the intentionally inert Host companion.
