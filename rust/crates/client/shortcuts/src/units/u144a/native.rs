//! Trusted native-window input and preference storage adapters.

use std::{path::PathBuf, sync::Arc};

use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::tokio;

use super::binding::ShortcutCommandId;
use super::persistence::{ShortcutRevision, ShortcutStorage};

/// Browser-profile and origin-local preference key, retained as the compatibility identity.
pub const SHORTCUT_STORAGE_KEY: &str = "dsh.keybindings.v1";

/// Native input carries the accepted configuration identity; frame names identify
/// the focused embedded document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DesktopShortcutInput {
    Menu {
        revision: ShortcutRevision,
        #[serde(rename = "commandId")]
        command_id: ShortcutCommandId,
    },
    Keyboard {
        revision: ShortcutRevision,
        #[serde(rename = "frameName")]
        frame_name: String,
        code: String,
        #[serde(rename = "secondCode", skip_serializing_if = "Option::is_none")]
        second_code: Option<String>,
        control: bool,
        alt: bool,
        shift: bool,
        meta: bool,
        repeat: bool,
    },
    Iframe {
        revision: ShortcutRevision,
        #[serde(rename = "frameName")]
        frame_name: String,
        code: String,
        #[serde(rename = "secondCode", skip_serializing_if = "Option::is_none")]
        second_code: Option<String>,
        control: bool,
        alt: bool,
        shift: bool,
        meta: bool,
        repeat: bool,
    },
    Webview {
        revision: ShortcutRevision,
        #[serde(rename = "frameName")]
        frame_name: String,
        code: String,
        #[serde(rename = "secondCode", skip_serializing_if = "Option::is_none")]
        second_code: Option<String>,
        control: bool,
        alt: bool,
        shift: bool,
        meta: bool,
        repeat: bool,
    },
}

impl DesktopShortcutInput {
    pub fn revision(&self) -> &str {
        match self {
            Self::Menu { revision, .. }
            | Self::Keyboard { revision, .. }
            | Self::Iframe { revision, .. }
            | Self::Webview { revision, .. } => revision,
        }
    }
}

/// Window-scoped native keyboard capability exposed to the product main frame.
pub trait DesktopKeyboardApi: Send + Sync {
    /// Subscribe to verified native input.
    fn subscribe(
        &self,
        listener: Box<dyn Fn(DesktopShortcutInput) + Send + Sync>,
    ) -> Box<dyn Fn() + Send + Sync>;
    /// Close the owning window if its configuration is still current.
    fn close_window(
        &self,
        revision: ShortcutRevision,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>;
}

/// Complete JSON-file shortcut storage. Writes replace the whole document through
/// a temporary file and atomic rename, matching the Desktop preload adapter's
/// complete-write guarantee.
pub struct FileShortcutStorage {
    path: PathBuf,
    write_lock: tokio::sync::Mutex<()>,
}

impl FileShortcutStorage {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

#[async_trait::async_trait]
impl ShortcutStorage for FileShortcutStorage {
    async fn read(&self) -> Result<Option<String>, String> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || match std::fs::read_to_string(path) {
            Ok(raw) => Ok(Some(raw)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        })
        .await
        .map_err(|error| error.to_string())?
    }

    async fn write(&self, raw: &str) -> Result<(), String> {
        let path = self.path.clone();
        let raw = raw.to_owned();
        let _guard = self.write_lock.lock().await;
        tokio::task::spawn_blocking(move || {
            let temporary = path.with_extension("tmp");
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&temporary, raw).map_err(|error| error.to_string())?;
            std::fs::rename(&temporary, &path).map_err(|error| error.to_string())?;
            Ok(())
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

/// Serialize concurrent writes through the process-local file adapter.
pub fn file_shortcut_storage(path: impl Into<PathBuf>) -> Arc<dyn ShortcutStorage> {
    Arc::new(FileShortcutStorage::new(path))
}
