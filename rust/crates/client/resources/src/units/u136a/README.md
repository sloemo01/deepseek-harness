# Resource registry

English | [中文](README.zh.md)

The renderer reads a stable `Source` per resource address. Providers share an embedder-selected value and failure type, so the registry does not choose a representation for individual protocols. `Provider::open` streams through its `StreamSink` and returns a lease whose disposal stops delivery and releases the producer. A finished stream keeps its last published snapshot; a failed frame keeps the most recent successful value.

Hold a subscription or a pin lease for as long as one caller needs the resource, and hold the registration lease for the lifetime of its provider. Losing the final holder closes the stream and resets its snapshot; dropping the provider ends all its open streams. The registry is single-threaded: queue provider frames onto the client dispatcher before calling the sink.

`LocalProvider` adapts a Rust stream to the registry. Supply the address-specific stream opener and the client dispatcher that spawns local futures. Dropping the open-stream lease aborts the consumer and drops the producer stream when the dispatcher next polls it; synchronous disposal also fences its sink immediately.
