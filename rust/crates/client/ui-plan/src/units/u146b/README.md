# Submitted plan documents

A saved plan address identifies a Session and invocation without storing plan text in layout state. Extract plan Markdown and its title from logged native and PTC tool calls. The resource provider starts with the current Session history page, holds its cut constant, and follows `Search::Earlier` until it finds the exact call or exhausts history. The adapter owns cancellation, page I/O, and the view.

The conversation adapter can render the native cards, pending-review link, and exit chip independently. The sidebar supplies its shared native Markdown element to the scrollable preview and owns resource acquisition and temporary-review lifetime.
