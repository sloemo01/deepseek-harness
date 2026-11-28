# Programmatic tool calling

The core tool executor supplies the outer/root call IDs, the permitted tools, the resolved program and authority policy, and a dispatcher that records and authorizes nested calls through the normal tool lifecycle. This crate owns nested call IDs and budget, cancellation, and bounded result text/completion. The tool definition and session event publication stay in the core tool executor.

Supply an isolated Node provider through `NodeBridge`. The provider must reject unsupported authority, bound transport messages before decoding, terminate the program and await teardown on cancellation, and release any retained state when requested. Dispatchers must settle requests on cancellation. This unit does not launch Node in-process or provide a Node executable adapter.
