//! Whole-client assembly tier.

pub mod bundle_roster;
pub mod modules;
pub mod remote_default_responses;
pub mod remote_proxies;
pub mod roster;
pub mod test_client;
pub mod vitest;

pub use bundle_roster::{WEB_PROFILE_BUNDLES, bundle_roster, web_app};
pub use modules::{MODULES_PACKAGE, create_in_process_modules, load_plugin_modules};
pub use remote_default_responses::remote_default_responses;
pub use remote_proxies::{inject_names, namespace_proxy};
pub use roster::{
    AssemblyPlan, ClientPluginModule, ClientRoster, ClientRosterRow, InjectSpec, WebBootBatch,
    WebBootEntry, WebBootGraph, assert_plan, graph_from_roster,
};
pub use test_client::{
    ConnectionStateFace, MountPoint, TestClient, TestClientOptions, create_test_client, message_of,
    resolve_mount_point, roster_of, settle,
};
pub use vitest::{ClientTestFixtures, create_client_test};
