//! Migration unit `u006b`: product analytics policy adapter for the shared
//! OTel service, ported from `packages/host/product-telemetry-otel/src/index.ts`.
//!
//! The TypeScript original is a Cordis `Service` registered under the context
//! key `productTelemetry`. The Rust port keeps the exact externally visible
//! behavior — configuration names, defaults, validation order, validation
//! messages, delegation to the shared OTel event reporter, and the bounded
//! shutdown drain — while remaining agnostic about the still-migrating Cordis
//! runtime. Composition glue (service registration on a context) belongs to
//! the integration stage; this unit owns the service behavior itself.

mod config;
mod record;
mod reporter;
mod service;

pub use config::{Compression, Config, ConfigError, DEFAULT_CHANNEL, DEFAULT_ENDPOINT};
pub use record::{AttributeValue, ProductTelemetryRecord, ProductTelemetryScalar, SeverityNumber};
pub use reporter::{
    EventLogReporter, EventReporterFactory, ExporterOptions, FailureReporter, ProcessorOptions,
    ResourceAttribute, Scope,
};
pub use service::{ProductTelemetry, ProductTelemetryError};
