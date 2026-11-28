//! Migration unit `u085a`: legacy LLM serializer/compatibility vocabulary.
//!
//! Contract decision: this is not the canonical LLM ownership plane. Oracle
//! `types.ts`/`message.ts` are owned by `u085b`, and oracle `index.ts` runtime
//! orchestration is owned by `u085c`. Providers may keep narrow wire-serializer
//! internals here only behind an explicit canonical boundary.

pub mod assembler;
pub mod assistant_stream;
pub mod attribution;
pub mod content;
pub mod error;
pub mod message;
pub mod retry_policy;
pub mod runtime;
pub mod stream_validation;
pub mod types;

pub use assembler::*;
pub use assistant_stream::*;
pub use attribution::*;
pub use content::*;
pub use error::*;
pub use message::*;
pub use retry_policy::*;
pub use runtime::*;
pub use stream_validation::*;
pub use types::*;
