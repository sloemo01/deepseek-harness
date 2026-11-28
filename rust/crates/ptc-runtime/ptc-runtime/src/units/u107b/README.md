# Programmatic tool calling runtime seam

This unit contains the native Rust form of `packages/ptc-runtime/ptc-runtime`: the `PtcRuntime` provider trait, exact reserved names and error codes, request/spec/result vocabulary, image and inspectable binding values, object-identity state owners, tri-state timeout input, and reason-carrying abort signals. Program outcomes remain fields on `PtcRunResult`; Rust errors represent service-contract or lifecycle failures.

The pre-existing `Runtime`/`NodeBridge` orchestration API is retained below the same module boundary. The core tool executor supplies outer/root call IDs, permitted tools, the resolved program and authority policy, and a dispatcher that records and authorizes nested calls through the normal tool lifecycle. This orchestration code owns nested call IDs and budget, cancellation, and bounded result text/completion. The tool definition and session event publication stay in the core tool executor.

Supply an isolated Node provider through `NodeBridge`. The provider must reject unsupported authority, bound transport messages before decoding, terminate the program and await teardown on cancellation, and release any retained state when requested. Dispatchers must settle requests on cancellation. This unit does not launch Node in-process or provide a Node executable adapter.
