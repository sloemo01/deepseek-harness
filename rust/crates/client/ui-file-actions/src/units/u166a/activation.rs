//! Client plugin activation composition.
//!
//! This module isolates the Cordis/window-dependent seams from the oracle's
//! platform-neutral file-action model. Native GPUI shells provide implementations
//! of the small traits here; a future browser shell can reuse the same model and
//! menu resolver while supplying Web clipboard/download implementations.

use std::rc::Rc;

use dsh_ui_prelude::{Icon, Locale};
use url::Url;

use crate::units::u166a::context_menus::{
    ContextMenuRegistry, FileMenuController, FileMenuRegistrations, MenuNotifier, MenuPlatform,
    WorkspaceFiles, WorkspaceSession, register_file_menus,
};
use crate::units::u166a::files::{BrowserFileActions, FileActions};
use crate::units::u166a::locales::{FileActionKey, NAMESPACE, lookup};
use crate::units::u166a::types::{DesktopFileActions, DownloadSink, SourceTransport};
use crate::units::u166a::{ICON_CONTRIBUTIONS, context_menu_icon};

/// One typed localized string in the `fileActions` namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocaleCatalogEntry {
    pub locale: Locale,
    pub key: FileActionKey,
    pub value: &'static str,
}

const ENTRY_COUNT: usize = 8 * 12;

const fn build_locale_entries() -> [LocaleCatalogEntry; ENTRY_COUNT] {
    let mut entries = [LocaleCatalogEntry {
        locale: Locale::En,
        key: FileActionKey::Finder,
        value: "",
    }; ENTRY_COUNT];
    let mut locale_index = 0;
    let mut index = 0;
    while locale_index < Locale::ALL.len() {
        let mut key_index = 0;
        while key_index < FileActionKey::ALL.len() {
            let locale = Locale::ALL[locale_index];
            let key = FileActionKey::ALL[key_index];
            entries[index] = LocaleCatalogEntry {
                locale,
                key,
                value: lookup(locale, key),
            };
            key_index += 1;
            index += 1;
        }
        locale_index += 1;
    }
    entries
}

/// Exact catalog registered by the oracle under namespace `fileActions`.
pub static FILE_ACTION_LOCALE_ENTRIES: [LocaleCatalogEntry; ENTRY_COUNT] = build_locale_entries();

/// Cross-lane facade for the Client service store. The service is exposed under
/// the oracle name `fileActions` by the implementer.
pub trait FileActionServiceProvider {
    fn provide_file_actions(&mut self, actions: Rc<dyn FileActions>);
}

/// Cross-lane facade for the dynamic locale registry.
pub trait LocaleRegistry {
    type Registration;

    fn register_file_actions(
        &mut self,
        namespace: &'static str,
        entries: &'static [LocaleCatalogEntry],
    ) -> Self::Registration;
}

/// Cross-lane facade for keyed `contextMenu.icon` registrations.
pub trait ContextMenuIconRegistry {
    type Registration;

    fn register_icon(&mut self, key: &'static str, icon: Icon) -> Self::Registration;
}

/// Platform/application inputs supplied by the shell once at activation.
pub struct ClientFileActionConfig {
    pub transport: Rc<dyn SourceTransport>,
    pub downloads: Rc<dyn DownloadSink>,
    /// Application origin corresponding to browser `location.origin`.
    pub local_origin: Url,
    /// Trusted native adapter corresponding to `window.dshDesktop.fileActions`.
    pub desktop: Option<Rc<dyn DesktopFileActions>>,
    pub workspace_files: Rc<dyn WorkspaceFiles>,
    pub workspace_session: Rc<dyn WorkspaceSession>,
    pub notifier: Rc<dyn MenuNotifier>,
    /// Locale binder supplied by the locale lane. It must read the current locale
    /// at invocation time just as `child.locale.bind('fileActions')` does.
    pub translate: Rc<dyn Fn(FileActionKey) -> String>,
    /// Document/base URI used to construct workspace media URLs.
    pub base_uri: String,
    pub platform: MenuPlatform,
}

/// Live activation-owned service and registration handles.
///
/// The shell owns this value for the plugin lifetime and calls [`Self::dispose`]
/// when unloading. Registration handle types belong to their cross-lane
/// registries; dropping them must withdraw the contribution, matching Cordis
/// effect disposal.
pub struct ClientFileActionActivation<L, I, M> {
    pub actions: Rc<BrowserFileActions>,
    pub menus: FileMenuRegistrations<M>,
    pub locale: L,
    pub icons: [I; 3],
}

impl<L, I, M> ClientFileActionActivation<L, I, M> {
    /// Abort action reads and feedback actions, then drop registration handles.
    pub fn dispose(self) {
        self.actions.dispose();
        self.menus.controller.dispose();
    }
}

/// Client plugin activation mirroring `src/client/index.ts` registration order:
/// service construction/provision first, then locale, icon and menu contributions.
pub fn apply_client<L, I, M>(
    service_provider: &mut impl FileActionServiceProvider,
    locale_registry: &mut L,
    icon_registry: &mut I,
    menu_registry: &mut M,
    config: ClientFileActionConfig,
) -> ClientFileActionActivation<L::Registration, I::Registration, M::Registration>
where
    L: LocaleRegistry,
    I: ContextMenuIconRegistry,
    M: ContextMenuRegistry,
{
    let actions = Rc::new(BrowserFileActions::new(
        config.transport,
        config.downloads,
        config.local_origin,
        config.desktop,
    ));
    service_provider.provide_file_actions(actions.clone());
    let locale = locale_registry.register_file_actions(NAMESPACE, &FILE_ACTION_LOCALE_ENTRIES);
    let icons = ICON_CONTRIBUTIONS.map(|(key, glyph)| {
        let icon = context_menu_icon(key)
            .unwrap_or_else(|| panic!("icon contribution {key} maps to glyph {glyph}"));
        icon_registry.register_icon(key, icon)
    });
    let controller = FileMenuController::new(
        actions.clone(),
        config.workspace_files,
        config.workspace_session,
        config.notifier,
        move |key| (config.translate)(key),
        config.base_uri,
        config.platform,
    );
    let menus = register_file_menus(menu_registry, controller);
    ClientFileActionActivation {
        actions,
        menus,
        locale,
        icons,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;

    use dsh_prelude::futures::future::LocalBoxFuture;

    use super::*;
    use crate::units::u166a::context_menus::{
        MenuContribution, MenuNotification, WorkspacePathAction,
    };
    use crate::units::u166a::locales::FileActionKey;
    use crate::units::u166a::types::{
        Cancellation, FileActionError, FileSaveResult, NativeSaveRequest, SourceBytes,
    };

    #[derive(Default)]
    struct Events(RefCell<Vec<String>>);

    impl FileActionServiceProvider for Events {
        fn provide_file_actions(&mut self, _actions: Rc<dyn FileActions>) {
            self.0.borrow_mut().push("provide".to_owned());
        }
    }

    impl LocaleRegistry for Events {
        type Registration = usize;

        fn register_file_actions(
            &mut self,
            namespace: &'static str,
            entries: &'static [LocaleCatalogEntry],
        ) -> Self::Registration {
            assert_eq!(namespace, NAMESPACE);
            assert_eq!(entries.len(), 96);
            self.0.borrow_mut().push("locale".to_owned());
            1
        }
    }

    impl ContextMenuIconRegistry for Events {
        type Registration = usize;

        fn register_icon(&mut self, key: &'static str, _icon: Icon) -> Self::Registration {
            self.0.borrow_mut().push(format!("icon:{key}"));
            1
        }
    }

    impl ContextMenuRegistry for Events {
        type Registration = usize;

        fn register(&mut self, contribution: MenuContribution) -> Self::Registration {
            self.0
                .borrow_mut()
                .push(format!("menu:{}:{}", contribution.id, contribution.order));
            1
        }
    }

    impl SourceTransport for Events {
        fn fetch<'a>(
            &'a self,
            _url: &'a str,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'a, Result<SourceBytes, FileActionError>> {
            Box::pin(async { Err(FileActionError::OriginalUnavailable) })
        }
    }

    impl DownloadSink for Events {
        fn request_download(
            &self,
            _name: String,
            _content: SourceBytes,
        ) -> LocalBoxFuture<'static, Result<(), FileActionError>> {
            Box::pin(async { Ok(()) })
        }
    }

    impl DesktopFileActions for Events {
        fn save(
            &self,
            _request: NativeSaveRequest,
        ) -> LocalBoxFuture<'static, Result<FileSaveResult, FileActionError>> {
            Box::pin(async { Ok(FileSaveResult::Cancelled) })
        }

        fn read_clipboard_image(
            &self,
            _url: String,
        ) -> LocalBoxFuture<'static, Result<SourceBytes, FileActionError>> {
            Box::pin(async { Err(FileActionError::UnsupportedSource) })
        }
    }

    impl WorkspaceFiles for Events {
        fn stat(
            &self,
            _session_id: String,
            _path: String,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'static, Result<Option<String>, FileActionError>> {
            Box::pin(async { Ok(None) })
        }

        fn read_bytes(
            &self,
            _session_id: String,
            _path: String,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'static, Result<Arc<[u8]>, FileActionError>> {
            Box::pin(async { Err(FileActionError::OriginalUnavailable) })
        }
    }

    impl WorkspaceSession for Events {
        fn open_workspace_path(
            &self,
            _path: String,
            _action: WorkspacePathAction,
            _cancellation: Cancellation,
        ) -> LocalBoxFuture<'static, Result<bool, FileActionError>> {
            Box::pin(async { Ok(true) })
        }
    }

    impl MenuNotifier for Events {
        fn notify(&self, _notification: MenuNotification) {}
    }

    #[test]
    fn client_activation_registers_in_oracle_order() {
        let services = Rc::new(Events::default());
        let mut provider = Events::default();
        let events = provider.0.borrow().len();
        assert_eq!(events, 0);
        let mut locale = Events::default();
        let mut icons = Events::default();
        let mut menus = Events::default();
        let activation = apply_client(
            &mut provider,
            &mut locale,
            &mut icons,
            &mut menus,
            ClientFileActionConfig {
                transport: services.clone(),
                downloads: services.clone(),
                local_origin: Url::parse("https://app.example/").unwrap(),
                desktop: None,
                workspace_files: services.clone(),
                workspace_session: services.clone(),
                notifier: services.clone(),
                translate: Rc::new(|key| lookup(Locale::En, key).to_owned()),
                base_uri: "https://app.example/".to_owned(),
                platform: MenuPlatform::Darwin,
            },
        );
        assert!(!activation.actions.can_save_as());
        assert_eq!(provider.0.borrow().as_slice(), ["provide"]);
        assert_eq!(locale.0.borrow().as_slice(), ["locale"]);
        assert_eq!(
            icons.0.borrow().as_slice(),
            [
                "icon:file-actions.copy",
                "icon:file-actions.download",
                "icon:file-actions.save"
            ]
        );
        assert_eq!(
            menus.0.borrow().as_slice(),
            ["menu:file-actions.file:200", "menu:file-actions.image:100"]
        );
        assert_eq!(FILE_ACTION_LOCALE_ENTRIES[0].key, FileActionKey::Finder);
        assert_eq!(FILE_ACTION_LOCALE_ENTRIES[0].value, "Show in Finder");
    }
}
