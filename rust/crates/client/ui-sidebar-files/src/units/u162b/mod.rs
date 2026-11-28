//! Migration unit `u162b`: files face, directory lifecycle, preferences, locales,
//! navigator layout constants, and plugin mounting contract.

pub mod directory_node;
pub mod face;
pub mod locales;
pub mod navigator_layout;
pub mod plugin;
pub mod remote;
pub mod search_preferences;

pub use directory_node::{
    DirectoryNode, DirectoryNodeDriver, DirectoryWatchError, DirectoryWatchEvent,
    DirectoryWatchStream,
};
pub use face::{
    ElementHandle, FilesFace, FilesNativeHost, ReleaseGuard, SidebarRightTabNavigation,
};
pub use locales::{DICTIONARIES, SIDEBAR_FILES_NS, copy, interpolate, keys, translate};
pub use navigator_layout::{FILL_BELOW, FULLSCREEN_QUERY, fullscreen_viewport};
pub use plugin::{
    FILES_ID, FILES_KIND, FilesCommandHost, FilesCommandResolution, FilesCommandTarget,
    FilesPlacementBook, FilesRegistration, INJECT, WORKSPACE_FILES_ALIASES,
    WORKSPACE_FILES_COMMAND, WORKSPACE_FILES_REGIONS, locale_namespace, registration_plan,
    resolve_workspace_files_command, slots, workspace_files_shortcut_defaults,
};
pub use remote::{
    HostObservable, ListWorkspaceDirectory, SidebarRightTabDefinition, TabTypeRegistry,
    WatchWorkspaceDirectory, WorkspaceDirectoryListing, WorkspaceFilesListRemote,
    WorkspaceFilesWatchRemote, can_open_of, create_list, create_watch, internal_watch_error,
};
pub use search_preferences::{
    SEARCH_PREFERENCES_KEY, WorkspacePreferenceSource, WorkspaceSearchPreferenceBook,
    create_search_preference_book, workspace_key,
};
