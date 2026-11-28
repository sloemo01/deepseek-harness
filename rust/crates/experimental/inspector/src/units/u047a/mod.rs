//! Migration unit `u047a`.
//!
//! Shared bridge codecs, Client source machinery, Host lifecycle, and package entry:
//!
//! - [`buffer`]: realm-neutral bounded source buffering (`shared/bridge/buffer.ts`).
//! - [`control_codec`]: lifecycle control decoders (`shared/bridge/control-codec.ts`),
//!   re-exported from the single implementation in `u046b::control`.
//! - [`value_codec`]: exact Client Runtime value/result decoders — cross-lane facade
//!   for u046a's unlanded `value-codec.ts`; see module docs.
//! - [`command_codec`]: Client Runtime command decoder
//!   (`shared/bridge/messages/runtime/command-codec.ts`); the command types themselves
//!   (`commands.ts`) are owned by `u046a::cdp`.
//! - [`console_frames`]: Client Console transport frames
//!   (`shared/bridge/messages/runtime/console-frames.ts`).
//! - [`query_codec`]: query response direction of
//!   `shared/bridge/messages/query/codec.ts` (the request direction lives in u046a).
//! - [`publisher`]: reconnecting Client observation publisher
//!   (`client/bridge/publisher.ts`) behind native socket/timer facades.
//! - [`console`]: Client Console observer (`client/cdp/console.ts`) behind realm
//!   platform facades.
//! - [`properties`]: lazy Client property enumeration (`client/cdp/properties.ts`)
//!   behind the realm introspection facade.
//! - [`realm`]: stable Client source identity (`client/inspection/realm.ts`) behind
//!   storage/lock/environment facades.
//! - [`lifecycle`]: Inspector Worker lifecycle containment (`host/bridge/lifecycle.ts`)
//!   behind worker/timer facades.
//! - [`plugin`]: Client plugin session state machine (`client/plugin.ts`).
//! - [`index`]: package entry configuration and service surface (`src/index.ts`).
//! - [`vite`] / [`vite_inputs`]: deterministic DevTools frontend build pipeline logic
//!   (`scripts/devtools/vite.ts`); bundling itself stays a JavaScript toolchain step.

pub mod buffer;
pub mod command_codec;
pub mod console;
pub mod console_frames;
pub mod control_codec;
pub mod index;
pub mod lifecycle;
pub mod plugin;
pub mod properties;
pub mod publisher;
pub mod query_codec;
pub mod realm;
pub mod value_codec;
pub mod vite;
pub mod vite_inputs;

pub use buffer::*;
pub use command_codec::*;
pub use console::*;
pub use console_frames::*;
pub use control_codec::*;
pub use lifecycle::*;
pub use plugin::*;
pub use properties::*;
pub use publisher::*;
pub use query_codec::*;
pub use realm::*;
pub use value_codec::*;
