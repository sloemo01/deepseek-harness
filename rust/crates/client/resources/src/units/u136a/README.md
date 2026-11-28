# Resource registry

The renderer reads a stable `Source` per resource address. Providers share an embedder-selected value and failure type, so the registry does not choose a representation for individual protocols. `Provider::open` streams through its `StreamSink` and returns a lease whose disposal stops delivery and releases the producer. A finished stream keeps its last published snapshot; a failed frame keeps the most recent successful value.

Hold a subscription or a pin lease for as long as one caller needs the resource, and hold the registration lease for the lifetime of its provider. Losing the final holder closes the stream and resets its snapshot; dropping the provider ends all its open streams. The registry is single-threaded: queue provider frames onto the client dispatcher before calling the sink.
