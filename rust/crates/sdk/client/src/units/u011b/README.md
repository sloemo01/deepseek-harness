# Migration unit u011b — SDK client

Native Rust implementation of SDK client launch resolution, timeout defaults,
notification wire shape, and subscription semantics: filtered delivery,
throwing-filter isolation, death-drain behavior, and close-drops behavior.
Subprocess spawn/dispose and request correlation use the protocol transport;
that adapter integration is the remaining host-process seam.
