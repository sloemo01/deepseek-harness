//! Migration unit `u126a` — Chat row contracts, auxiliary transcript chrome,
//! settings rows, and registration facades.
//!
//! The main transcript projection already lives in `u115a`. This unit keeps the
//! exact semantics of the TypeScript files assigned to part 5 while deliberately
//! depending on `u115a` for shared durable node/value types. Where the web
//! composition reached another feature through slots or Cordis services, the
//! native port exposes a narrow trait or callback facade in this scope rather
//! than editing another lane.

pub mod approval;
pub mod aside;
pub mod commands;
pub mod contracts;
pub mod controller;
pub mod conversation_nodes;
pub mod fence;
pub mod file_path;
pub mod markdown;
pub mod performance;
pub mod quota;
pub mod reasoning;
pub mod running;
pub mod settings_rows;
pub mod state;
pub mod stores;
pub mod system_prompt;
pub mod turn_process_view;
pub mod turn_trigger;
pub mod user_content;

pub use approval::*;
pub use aside::*;
pub use commands::*;
pub use contracts::*;
pub use conversation_nodes::*;
pub use fence::*;
pub use file_path::*;
pub use markdown::*;
pub use performance::*;
pub use quota::*;
pub use reasoning::*;
pub use running::*;
pub use settings_rows::*;
pub use state::*;
pub use stores::*;
pub use system_prompt::*;
pub use turn_process_view::*;
pub use turn_trigger::*;
pub use user_content::*;

pub use controller::ControllerSessionDirectory;
