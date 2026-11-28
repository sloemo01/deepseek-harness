# Legacy iframe provider

Native GPUI has no page global, iframe, or same-origin DOM objects. A compatibility loader can translate a historical provider name only for a plugin it knows needs headless execution and only when it has a suitable legacy engine. Reject requested browser globals or shared page references explicitly. Do not infer compatibility from a missing capability declaration. There is no default substitute provider and no product UI transport through this boundary.
