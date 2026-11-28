//! Original-file actions independent of menu or image component ownership.
//!
//! This unit ports `packages/client/ui-file-actions`: original-byte save/copy
//! behavior, exact export naming, localized menu copy, workspace file/image menu
//! resolution, completion feedback data, and native GPUI icon entries. Browser
//! object URLs are represented as bounded native byte transfers; the desktop
//! shell, workspace remote API, download owner and context-menu registry are
//! narrow documented facades because those lanes are implemented independently.

mod activation;
mod clipboard;
mod context_menus;
mod files;
mod locales;
mod mime_types;
mod naming;
mod types;
mod workspace_path;

pub use activation::{
    ClientFileActionActivation, ClientFileActionConfig, ContextMenuIconRegistry,
    FILE_ACTION_LOCALE_ENTRIES, FileActionServiceProvider, LocaleCatalogEntry, LocaleRegistry,
    apply_client,
};
pub use clipboard::GpuiClipboardImageSink;
pub use context_menus::{
    ContextMenuRegistry, FileMenuCommand, FileMenuController, FileMenuRegistrations,
    FileMenuResolver, FileMenuTarget, ICON_CONTRIBUTIONS, ImageMenuResolver, ImageMenuTarget,
    MenuContribution, MenuItem, MenuNotification, MenuNotifier, MenuPlatform, MenuResolver,
    RevealNotificationAction, WorkspaceFiles, WorkspacePathAction, WorkspaceSession,
    context_menu_icon, register_file_menus,
};
pub use files::{
    BrowserFileActions, FileActions, ReqwestSourceTransport, convert_image_to_png, decode_data_url,
};
pub use locales::{
    FileActionKey, ICON_COPY_KEY, ICON_DOWNLOAD_KEY, ICON_SAVE_KEY, NAMESPACE, lookup,
};
pub use naming::{
    DragFileName, compatible_extension, export_name, mime_type_for_path, preferred_extension,
    resolve_drag_file_name,
};
pub use types::{
    Cancellation, ClipboardImageSink, DesktopFileActions, DownloadSink, FileActionError,
    FileActionSource, FileSaveResult, NativeSaveContent, NativeSaveRequest, SaveMode, SourceBytes,
    SourceReader, SourceTransport, normalize_blob_type,
};
pub use workspace_path::{file_media_url, final_path_segment, is_absolute_workspace_path};

/// Create the plugin's locale binding for a fixed application locale.
pub fn translator(locale: dsh_ui_prelude::Locale) -> impl Fn(FileActionKey) -> String {
    move |key| lookup(locale, key).to_owned()
}

/// Register the client package without adding Host behavior, matching the
/// oracle's empty Host Loader entry.
pub fn apply() {}
