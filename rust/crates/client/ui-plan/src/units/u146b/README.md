# Submitted plan documents

A saved plan address identifies a Session and invocation without storing plan text in layout state. Extract plan Markdown and its title from logged native and PTC tool calls. The resource provider starts with the current Session history page, holds its cut constant, and follows `Search::Earlier` until it finds the exact call or exhausts history. The adapter owns cancellation, page I/O, and the view.
