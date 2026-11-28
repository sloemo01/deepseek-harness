//! Original-file menu contributions owned by the file-action capability.

use std::rc::Rc;
use std::sync::Arc;

use dsh_prelude::futures::future::LocalBoxFuture;
use dsh_ui_prelude::gpui::AsyncApp;
use dsh_ui_prelude::{Icon, icon};

use crate::units::u166a::clipboard::GpuiClipboardImageSink;
use crate::units::u166a::files::FileActions;
use crate::units::u166a::locales::{
    FileActionKey, ICON_COPY_KEY, ICON_DOWNLOAD_KEY, ICON_SAVE_KEY,
};
use crate::units::u166a::naming::mime_type_for_path;
use crate::units::u166a::types::{
    Cancellation, FileActionError, FileActionSource, FileSaveResult, SaveMode, SourceBytes,
};
use crate::units::u166a::workspace_path::{file_media_url, final_path_segment};

/// File-target resolver input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMenuTarget {
    pub session_id: String,
    pub path: String,
}

/// Image-target resolver input. `url` must identify the original image.
#[derive(Clone, Debug, Default)]
pub struct ImageMenuTarget {
    pub session_id: Option<String>,
    pub path: Option<String>,
    pub url: String,
    pub name: Option<String>,
    pub media_type: Option<String>,
}

/// Workspace file metadata and authorized original bytes.
///
/// Cross-lane facade for `remote.workspaceFiles`. `stat` returns the Host's
/// absolute path when the file exists and is readable. `read_bytes` is the
/// authorized carrier used instead of direct filesystem access.
pub trait WorkspaceFiles {
    fn stat(
        &self,
        session_id: String,
        path: String,
        cancellation: Cancellation,
    ) -> LocalBoxFuture<'static, Result<Option<String>, FileActionError>>;

    fn read_bytes(
        &self,
        session_id: String,
        path: String,
        cancellation: Cancellation,
    ) -> LocalBoxFuture<'static, Result<Arc<[u8]>, FileActionError>>;
}

/// Session-owned workspace path operations.
///
/// Cross-lane facade for `remote.session.openWorkspacePath`; implementers must
/// authorize the path and action exactly as the Host API does.
pub trait WorkspaceSession {
    fn open_workspace_path(
        &self,
        path: String,
        action: WorkspacePathAction,
        cancellation: Cancellation,
    ) -> LocalBoxFuture<'static, Result<bool, FileActionError>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspacePathAction {
    Reveal,
}

/// Data needed by the notification action. The context-menu owner invokes
/// [`FileMenuController::run_notification_action`] when the user chooses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevealNotificationAction {
    pub label: String,
    pub failure_label: String,
    pub path: String,
}

/// Completion feedback passed to the context-menu notification owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuNotification {
    pub message: String,
    pub success: bool,
    pub action: Option<RevealNotificationAction>,
}

/// Cross-lane facade for `contextMenus.notify`.
pub trait MenuNotifier {
    fn notify(&self, notification: MenuNotification);
}

/// Executable operation behind one menu row.
#[derive(Clone, Debug)]
pub enum FileMenuCommand {
    CopyImage(FileActionSource),
    Save {
        source: FileActionSource,
        mode: SaveMode,
    },
}

/// One resolver-produced row. `id` is the oracle's fragment; the context-menu
/// registry qualifies it as `<contribution>/<id>` just as the TypeScript registry does.
#[derive(Clone, Debug)]
pub struct MenuItem {
    pub id: &'static str,
    pub icon_key: &'static str,
    pub separator_before: bool,
    pub disabled: bool,
    pub failure_label: String,
    pub label: String,
    pub command: FileMenuCommand,
}

impl MenuItem {
    pub fn qualified_id(&self, contribution: &str) -> String {
        format!("{contribution}/{id}", id = self.id)
    }
}

/// Platform label switch formerly read from `document.documentElement.dataset.platform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPlatform {
    Darwin,
    Other,
}

type Translator = Rc<dyn Fn(FileActionKey) -> String>;

/// Asynchronous file-target resolver carried by a menu registration.
pub type FileMenuResolver = Arc<
    dyn Fn(
        FileMenuTarget,
        Cancellation,
    ) -> LocalBoxFuture<'static, Result<Vec<MenuItem>, FileActionError>>,
>;

/// Synchronous image-target resolver carried by a menu registration.
pub type ImageMenuResolver = Arc<dyn Fn(ImageMenuTarget) -> Vec<MenuItem>>;

/// Resolver shape depends on the contribution target, exactly as in the oracle.
#[derive(Clone)]
pub enum MenuResolver {
    File(FileMenuResolver),
    Image(ImageMenuResolver),
}

/// Registration payload consumed by the context-menu lane.
pub struct MenuContribution {
    pub id: &'static str,
    pub target: &'static str,
    pub order: u16,
    pub resolver: MenuResolver,
}

/// Cross-lane facade for `ctx.contextMenus.register`. Implementations store the
/// contribution, resolve rows through the supplied resolver and withdraw it when
/// the returned registration is disposed.
pub trait ContextMenuRegistry {
    type Registration;
    fn register(&mut self, contribution: MenuContribution) -> Self::Registration;
}

/// Both registrations plus the controller needed to execute row commands and
/// notification actions.
pub struct FileMenuRegistrations<R> {
    pub file: R,
    pub image: R,
    pub controller: FileMenuController,
}

/// File/image menu resolver and operation executor for one plugin activation.
#[derive(Clone)]
pub struct FileMenuController {
    actions: Rc<dyn FileActions>,
    feedback_lifetime: Cancellation,
    workspace_files: Rc<dyn WorkspaceFiles>,
    workspace_session: Rc<dyn WorkspaceSession>,
    notifier: Rc<dyn MenuNotifier>,
    translate: Translator,
    base_uri: String,
    platform: MenuPlatform,
}

impl FileMenuController {
    pub const FILE_CONTRIBUTION: &'static str = "file-actions.file";
    pub const IMAGE_CONTRIBUTION: &'static str = "file-actions.image";
    pub const FILE_ORDER: u16 = 200;
    pub const IMAGE_ORDER: u16 = 100;

    pub fn new(
        actions: Rc<dyn FileActions>,
        workspace_files: Rc<dyn WorkspaceFiles>,
        workspace_session: Rc<dyn WorkspaceSession>,
        notifier: Rc<dyn MenuNotifier>,
        translate: impl Fn(FileActionKey) -> String + 'static,
        base_uri: impl Into<String>,
        platform: MenuPlatform,
    ) -> Self {
        Self {
            actions,
            feedback_lifetime: Cancellation::default(),
            workspace_files,
            workspace_session,
            notifier,
            translate: Rc::new(translate),
            base_uri: base_uri.into(),
            platform,
        }
    }

    /// Cancellation token backing the menu feedback lifetime owned by registration.
    pub fn cancellation(&self) -> Cancellation {
        self.feedback_lifetime.clone()
    }

    /// Cancel completion feedback actions when the menu registrations unload.
    pub fn dispose(&self) {
        self.feedback_lifetime.cancel();
    }

    fn text(&self, key: FileActionKey) -> String {
        (self.translate)(key)
    }

    fn authorized_reader(
        &self,
        session_id: String,
        path: String,
        media_type: String,
        error: &'static str,
    ) -> crate::units::u166a::types::SourceReader {
        let workspace = self.workspace_files.clone();
        Arc::new(move |cancellation| {
            let workspace = workspace.clone();
            let session_id = session_id.clone();
            let path = path.clone();
            let media_type = media_type.clone();
            Box::pin(async move {
                let bytes = workspace
                    .read_bytes(session_id, path, cancellation.clone())
                    .await
                    .map_err(|read_error| {
                        if cancellation.is_cancelled() {
                            read_error
                        } else {
                            FileActionError::message(error)
                        }
                    })?;
                Ok(SourceBytes::new(bytes.to_vec(), media_type))
            })
        })
    }

    fn copy_item(
        &self,
        id: &'static str,
        source: FileActionSource,
        separator_before: bool,
        disabled: bool,
    ) -> MenuItem {
        MenuItem {
            id,
            icon_key: ICON_COPY_KEY,
            separator_before,
            disabled,
            failure_label: self.text(FileActionKey::CopyFailed),
            label: self.text(FileActionKey::CopyImage),
            command: FileMenuCommand::CopyImage(source),
        }
    }

    fn save_item(&self, source: FileActionSource, mode: SaveMode, disabled: bool) -> MenuItem {
        let save_as = mode == SaveMode::SaveAs;
        MenuItem {
            id: if save_as { "saveAs" } else { "download" },
            icon_key: if save_as {
                ICON_SAVE_KEY
            } else {
                ICON_DOWNLOAD_KEY
            },
            separator_before: false,
            disabled,
            failure_label: self.text(FileActionKey::SaveFailed),
            label: self.text(if save_as {
                FileActionKey::SaveAs
            } else {
                FileActionKey::Download
            }),
            command: FileMenuCommand::Save { source, mode },
        }
    }

    /// Resolve original-file operations. Failed metadata disables operations
    /// that require the source file but does not remove the menu contribution.
    pub async fn resolve_file_menu(
        &self,
        target: FileMenuTarget,
        cancellation: Cancellation,
    ) -> Result<Vec<MenuItem>, FileActionError> {
        let absolute_path = self
            .workspace_files
            .stat(
                target.session_id.clone(),
                target.path.clone(),
                cancellation.clone(),
            )
            .await
            .ok()
            .flatten();
        if cancellation.is_cancelled() {
            return Err(FileActionError::Cancelled);
        }
        let available = absolute_path.is_some();
        let media_type = mime_type_for_path(&target.path).unwrap_or("").to_owned();
        let source_path = absolute_path.as_deref().unwrap_or(&target.path);
        let url =
            file_media_url(&self.base_uri, source_path).unwrap_or_else(|| target.path.clone());
        let source = FileActionSource {
            url,
            read: Some(self.authorized_reader(
                target.session_id,
                target.path.clone(),
                media_type.clone(),
                "Original file unavailable",
            )),
            name: Some(final_path_segment(&target.path).to_owned()),
            media_type: Some(media_type.clone()),
        };
        let mut items = Vec::new();
        if media_type.starts_with("image/") {
            items.push(self.copy_item("copyImage", source.clone(), true, !available));
        }
        if media_type.starts_with("image/") || !self.actions.can_save_as() {
            items.push(self.save_item(source.clone(), SaveMode::Download, !available));
        }
        if self.actions.can_save_as() {
            items.push(self.save_item(source, SaveMode::SaveAs, !available));
        }
        Ok(items)
    }

    /// Resolve operations for an original image rendered anywhere in the client.
    pub fn resolve_image_menu(&self, target: ImageMenuTarget) -> Vec<MenuItem> {
        let name = target.name.clone().or_else(|| {
            target
                .path
                .as_deref()
                .map(|path| final_path_segment(path).to_owned())
        });
        let media_type = target
            .media_type
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                mime_type_for_path(name.as_deref().unwrap_or(&target.url)).map(str::to_owned)
            });
        let read = match (&target.session_id, &target.path) {
            (Some(session_id), Some(path)) => Some(self.authorized_reader(
                session_id.clone(),
                path.clone(),
                media_type.clone().unwrap_or_default(),
                "Original image unavailable",
            )),
            _ => None,
        };
        let source = FileActionSource {
            url: target.url,
            read,
            name,
            media_type,
        };
        let mut items = vec![
            self.copy_item("copy", source.clone(), false, false),
            self.save_item(source.clone(), SaveMode::Download, false),
        ];
        if self.actions.can_save_as() {
            items.push(self.save_item(source, SaveMode::SaveAs, false));
        }
        items
    }

    /// Execute a resolver-produced command and publish completion feedback.
    pub async fn execute(
        &self,
        command: &FileMenuCommand,
        cx: &mut AsyncApp,
    ) -> Result<(), FileActionError> {
        match command {
            FileMenuCommand::CopyImage(source) => {
                let mut clipboard = GpuiClipboardImageSink::new(cx);
                self.actions.copy_image(source, &mut clipboard).await?;
                self.notifier.notify(MenuNotification {
                    message: self.text(FileActionKey::Copied),
                    success: true,
                    action: None,
                });
                Ok(())
            }
            FileMenuCommand::Save { source, mode } => self.save_and_notify(source, *mode).await,
        }
    }

    async fn save_and_notify(
        &self,
        source: &FileActionSource,
        mode: SaveMode,
    ) -> Result<(), FileActionError> {
        let result = self.actions.save(source, mode).await?;
        if self.feedback_lifetime.is_cancelled() {
            return Err(FileActionError::Disposed);
        }
        if result == FileSaveResult::Cancelled {
            return Ok(());
        }
        let message_key = match result {
            FileSaveResult::Requested => FileActionKey::DownloadStarted,
            FileSaveResult::Saved { .. } if mode == SaveMode::Download => FileActionKey::Downloaded,
            FileSaveResult::Saved { .. } => FileActionKey::Saved,
            FileSaveResult::Cancelled => unreachable!(),
        };
        let action = match &result {
            FileSaveResult::Saved { path } => Some(RevealNotificationAction {
                label: self.text(if self.platform == MenuPlatform::Darwin {
                    FileActionKey::Finder
                } else {
                    FileActionKey::Reveal
                }),
                failure_label: self.text(FileActionKey::RevealError),
                path: path.clone(),
            }),
            _ => None,
        };
        self.notifier.notify(MenuNotification {
            message: self.text(message_key),
            success: true,
            action,
        });
        Ok(())
    }

    /// Run the notification's reveal action. Its lifetime is tied to the plugin,
    /// matching the oracle's abort check before the Host operation.
    pub async fn run_notification_action(
        &self,
        action: &RevealNotificationAction,
    ) -> Result<(), FileActionError> {
        if self.feedback_lifetime.is_cancelled() {
            return Err(FileActionError::Disposed);
        }
        let opened = self
            .workspace_session
            .open_workspace_path(
                action.path.clone(),
                WorkspacePathAction::Reveal,
                self.feedback_lifetime.clone(),
            )
            .await?;
        if opened {
            Ok(())
        } else {
            Err(FileActionError::FileLocationUnavailable)
        }
    }
}

/// Register original-byte operations without requiring an application-opening plugin.
///
/// This mirrors `registerFileMenus`: the file contribution is registered first
/// at order 200, then the image contribution at order 100. The registry owns
/// disposal of both returned handles.
pub fn register_file_menus<R: ContextMenuRegistry>(
    registry: &mut R,
    controller: FileMenuController,
) -> FileMenuRegistrations<R::Registration> {
    let file_controller = controller.clone();
    let file = registry.register(MenuContribution {
        id: FileMenuController::FILE_CONTRIBUTION,
        target: "file",
        order: FileMenuController::FILE_ORDER,
        resolver: MenuResolver::File(Arc::new(move |target, cancellation| {
            let controller = file_controller.clone();
            Box::pin(async move { controller.resolve_file_menu(target, cancellation).await })
        })),
    });
    let image_controller = controller.clone();
    let image = registry.register(MenuContribution {
        id: FileMenuController::IMAGE_CONTRIBUTION,
        target: "image",
        order: FileMenuController::IMAGE_ORDER,
        resolver: MenuResolver::Image(Arc::new(move |target| {
            image_controller.resolve_image_menu(target)
        })),
    });
    FileMenuRegistrations {
        file,
        image,
        controller,
    }
}

/// Native GPUI icon for one keyed context-menu icon registration.
pub fn context_menu_icon(key: &str) -> Option<Icon> {
    let glyph = match key {
        ICON_COPY_KEY => "copy-outline",
        ICON_DOWNLOAD_KEY => "download-outline",
        ICON_SAVE_KEY => "save-outline",
        _ => return None,
    };
    Some(icon(glyph))
}

/// Keyed icon contributions in registration order.
pub const ICON_CONTRIBUTIONS: [(&str, &str); 3] = [
    (ICON_COPY_KEY, "copy-outline"),
    (ICON_DOWNLOAD_KEY, "download-outline"),
    (ICON_SAVE_KEY, "save-outline"),
];

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use dsh_ui_prelude::Locale;
    use url::Url;

    use super::*;
    use crate::units::u166a::files::BrowserFileActions;
    use crate::units::u166a::translator;
    use crate::units::u166a::types::{
        Cancellation, DesktopFileActions, DownloadSink, NativeSaveRequest, SourceTransport,
    };

    struct Workspace {
        absolute: Option<String>,
    }

    impl WorkspaceFiles for Workspace {
        fn stat(
            &self,
            _session_id: String,
            _path: String,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'static, Result<Option<String>, FileActionError>> {
            let absolute = self.absolute.clone();
            Box::pin(async move { Ok(absolute) })
        }

        fn read_bytes(
            &self,
            _session_id: String,
            _path: String,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'static, Result<Arc<[u8]>, FileActionError>> {
            Box::pin(async { Ok(Arc::from(vec![1, 2, 3])) })
        }
    }

    struct Session;

    impl WorkspaceSession for Session {
        fn open_workspace_path(
            &self,
            _path: String,
            _action: WorkspacePathAction,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'static, Result<bool, FileActionError>> {
            Box::pin(async { Ok(true) })
        }
    }

    #[derive(Default)]
    struct Notifications(RefCell<Vec<MenuNotification>>);

    impl MenuNotifier for Notifications {
        fn notify(&self, notification: MenuNotification) {
            self.0.borrow_mut().push(notification);
        }
    }

    struct Desktop;

    impl DesktopFileActions for Desktop {
        fn save(
            &self,
            _request: NativeSaveRequest,
        ) -> LocalBoxFuture<'static, Result<FileSaveResult, FileActionError>> {
            Box::pin(async { Ok(FileSaveResult::Requested) })
        }

        fn read_clipboard_image(
            &self,
            _url: String,
        ) -> LocalBoxFuture<'static, Result<SourceBytes, FileActionError>> {
            Box::pin(async { Ok(SourceBytes::new(Vec::new(), "")) })
        }
    }

    impl DownloadSink for Desktop {
        fn request_download(
            &self,
            _name: String,
            _content: SourceBytes,
        ) -> LocalBoxFuture<'static, Result<(), FileActionError>> {
            Box::pin(async { Ok(()) })
        }
    }

    impl SourceTransport for Desktop {
        fn fetch<'a>(
            &'a self,
            _url: &'a str,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'a, Result<SourceBytes, FileActionError>> {
            Box::pin(async { Err(FileActionError::OriginalUnavailable) })
        }
    }

    fn make_controller(absolute: Option<String>, desktop: bool) -> FileMenuController {
        let platform = Rc::new(Desktop);
        let actions = BrowserFileActions::new(
            platform.clone(),
            platform.clone(),
            Url::parse("https://app.example/").unwrap(),
            desktop.then(|| platform as Rc<dyn DesktopFileActions>),
        );
        FileMenuController::new(
            Rc::new(actions),
            Rc::new(Workspace { absolute }),
            Rc::new(Session),
            Rc::new(Notifications::default()),
            translator(Locale::En),
            "https://app.example/base/",
            MenuPlatform::Darwin,
        )
    }

    fn target(path: &str) -> FileMenuTarget {
        FileMenuTarget {
            session_id: "files".to_owned(),
            path: path.to_owned(),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn file_image_menu_matches_oracle_order_labels_and_source() {
        let controller = make_controller(Some("/workspace/image.png".to_owned()), false);
        let items = controller
            .resolve_file_menu(target("image.png"), Cancellation::default())
            .await
            .unwrap();
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            ["copyImage", "download"]
        );
        assert!(items[0].separator_before);
        assert!(!items[0].disabled);
        assert_eq!(items[0].label, "Copy image");
        assert_eq!(items[1].label, "Download");
        let FileMenuCommand::CopyImage(source) = &items[0].command else {
            panic!("copy command")
        };
        assert_eq!(
            source.url,
            "https://app.example/base/api/file?path=%2Fworkspace%2Fimage.png"
        );
        assert_eq!(source.name.as_deref(), Some("image.png"));
        assert_eq!(source.media_type.as_deref(), Some("image/png"));
        let bytes = source.read.as_ref().unwrap()(Cancellation::default())
            .await
            .unwrap();
        assert_eq!(bytes.bytes.as_ref(), [1, 2, 3]);
        assert_eq!(bytes.media_type, "image/png");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn file_save_matrix_and_metadata_disable_match_oracle() {
        let web = make_controller(None, false);
        let items = web
            .resolve_file_menu(target("report.txt"), Cancellation::default())
            .await
            .unwrap();
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            ["download"]
        );
        assert!(items[0].disabled);

        let desktop = make_controller(Some("/workspace/report.txt".to_owned()), true);
        let items = desktop
            .resolve_file_menu(target("report.txt"), Cancellation::default())
            .await
            .unwrap();
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            ["saveAs"]
        );
        let items = desktop
            .resolve_file_menu(target("image.png"), Cancellation::default())
            .await
            .unwrap();
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            ["copyImage", "download", "saveAs"]
        );
    }

    #[test]
    fn image_menu_derives_name_type_and_order() {
        let controller = make_controller(None, false);
        let items = controller.resolve_image_menu(ImageMenuTarget {
            url: "https://example.com/image.png".to_owned(),
            ..ImageMenuTarget::default()
        });
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            ["copy", "download"]
        );
        let FileMenuCommand::CopyImage(source) = &items[0].command else {
            panic!("copy command")
        };
        assert_eq!(source.name, None);
        assert_eq!(source.media_type.as_deref(), Some("image/png"));
        assert!(source.read.is_none());

        let desktop_controller = make_controller(None, true);
        let items = desktop_controller.resolve_image_menu(ImageMenuTarget {
            session_id: Some("files".to_owned()),
            path: Some("folder/photo".to_owned()),
            url: "dsh-resource://image".to_owned(),
            name: Some("custom".to_owned()),
            media_type: Some("image/webp".to_owned()),
        });
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            ["copy", "download", "saveAs"]
        );
        let FileMenuCommand::CopyImage(source) = &items[0].command else {
            panic!("copy command")
        };
        assert_eq!(source.name.as_deref(), Some("custom"));
        assert_eq!(source.media_type.as_deref(), Some("image/webp"));
        assert!(source.read.is_some());
    }
}
