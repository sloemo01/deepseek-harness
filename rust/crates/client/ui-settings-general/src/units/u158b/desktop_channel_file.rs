//! Native shell carrier for the Desktop channel settings file.
//!
//! The TypeScript Desktop preload exposes this file only through a narrow IPC
//! bridge. Here the GPUI shell owns the same bridge directly, including
//! validation, unknown-field preservation, publication, and failure
//! classification; updater runtime application remains behind the coordinator
//! seam and is not inferred from a successful save.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dsh_ui_prelude::serde_json::{Map, Value, json};

use crate::units::u158a::types::{
    BridgeReply, DesktopChannelBridge, DesktopChannelChangeFailure, DesktopChannelChangeResult,
    DesktopChannelError, DesktopChannelState, DesktopUpdateChannel, Unsubscribe,
};

type Listener = Box<dyn Fn(DesktopChannelState) + 'static>;

enum ReadFailure {
    Io(io::ErrorKind),
    Format,
    Channel,
}

fn channel_value(channel: DesktopUpdateChannel) -> &'static str {
    match channel {
        DesktopUpdateChannel::Nightly => "nightly",
        DesktopUpdateChannel::Stable => "stable",
    }
}

fn parse_channel(value: Option<&Value>) -> Result<Option<DesktopUpdateChannel>, ReadFailure> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(channel)) if channel == "nightly" => {
            Ok(Some(DesktopUpdateChannel::Nightly))
        }
        Some(Value::String(channel)) if channel == "stable" => {
            Ok(Some(DesktopUpdateChannel::Stable))
        }
        Some(_) => Err(ReadFailure::Channel),
    }
}

fn read_document(path: &Path) -> Result<Option<Value>, ReadFailure> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ReadFailure::Io(error.kind())),
    };
    let value: Value =
        dsh_ui_prelude::serde_json::from_str(&raw).map_err(|_| ReadFailure::Format)?;
    if !value.is_object()
        || value
            .get("updates")
            .is_some_and(|updates| !updates.is_object())
    {
        return Err(ReadFailure::Format);
    }
    Ok(Some(value))
}

fn write_document(path: &Path, document: &Value) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let raw = format!(
        "{}\n",
        dsh_ui_prelude::serde_json::to_string_pretty(document)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
    );
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, raw)?;
    fs::rename(&temporary, path).or_else(|error| {
        let _ = fs::remove_file(&temporary);
        Err(error)
    })
}

/// File-backed implementation of the carrier channel bridge. Reads are fresh;
/// writes use a temporary sibling plus rename and never replace malformed input.
pub struct DesktopChannelFileBridge {
    path: PathBuf,
    packaged_channel: DesktopUpdateChannel,
    listeners: Rc<RefCell<Vec<(u64, Listener)>>>,
    next_listener: Cell<u64>,
}

impl DesktopChannelFileBridge {
    pub fn new(path: impl Into<PathBuf>, packaged_channel: DesktopUpdateChannel) -> Self {
        Self {
            path: path.into(),
            packaged_channel,
            listeners: Rc::new(RefCell::new(Vec::new())),
            next_listener: Cell::new(0),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Fresh state for startup. Invalid explicit channels are represented in
    /// state rather than hidden, exactly as the preload subscription does.
    pub fn state(&self) -> DesktopChannelState {
        match read_document(&self.path) {
            Err(ReadFailure::Io(_)) => DesktopChannelState {
                channel: None,
                packaged_channel: self.packaged_channel,
                changing: false,
                error: Some(DesktopChannelError::Read),
            },
            Err(ReadFailure::Format) => DesktopChannelState {
                channel: None,
                packaged_channel: self.packaged_channel,
                changing: false,
                error: Some(DesktopChannelError::Format),
            },
            Err(ReadFailure::Channel) => DesktopChannelState {
                channel: None,
                packaged_channel: self.packaged_channel,
                changing: false,
                error: Some(DesktopChannelError::Channel),
            },
            Ok(document) => {
                let explicit = document.as_ref().and_then(|document| {
                    document
                        .get("updates")
                        .and_then(|updates| updates.get("channel"))
                });
                match parse_channel(explicit) {
                    Ok(explicit) => DesktopChannelState {
                        channel: explicit.or(Some(self.packaged_channel)),
                        packaged_channel: self.packaged_channel,
                        changing: false,
                        error: None,
                    },
                    Err(ReadFailure::Channel) => DesktopChannelState {
                        channel: None,
                        packaged_channel: self.packaged_channel,
                        changing: false,
                        error: Some(DesktopChannelError::Channel),
                    },
                    Err(ReadFailure::Format) | Err(ReadFailure::Io(_)) => DesktopChannelState {
                        channel: None,
                        packaged_channel: self.packaged_channel,
                        changing: false,
                        error: Some(DesktopChannelError::Read),
                    },
                }
            }
        }
    }

    fn publish(&self, state: DesktopChannelState) -> DesktopChannelState {
        for (_, listener) in self.listeners.borrow().iter() {
            listener(state.clone());
        }
        state
    }

    fn save(
        &self,
        channel: DesktopUpdateChannel,
    ) -> Result<DesktopChannelState, DesktopChannelChangeFailure> {
        let mut document = match read_document(&self.path) {
            Ok(document) => document.unwrap_or_else(|| json!({})),
            Err(ReadFailure::Format | ReadFailure::Channel) => {
                return Err(DesktopChannelChangeFailure::Format);
            }
            Err(ReadFailure::Io(kind)) => {
                return Err(if kind == io::ErrorKind::PermissionDenied {
                    DesktopChannelChangeFailure::Permission
                } else {
                    DesktopChannelChangeFailure::Save
                });
            }
        };
        if !document.is_object() {
            return Err(DesktopChannelChangeFailure::Format);
        }
        let root = document
            .as_object_mut()
            .expect("object document checked before mutation");
        if !root.contains_key("updates") {
            root.insert("updates".to_owned(), Value::Object(Map::new()));
        }
        let updates = root
            .get_mut("updates")
            .and_then(Value::as_object_mut)
            .ok_or(DesktopChannelChangeFailure::Format)?;
        updates.insert(
            "channel".to_owned(),
            Value::String(channel_value(channel).to_owned()),
        );
        write_document(&self.path, &document).map_err(|error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                DesktopChannelChangeFailure::Permission
            } else {
                DesktopChannelChangeFailure::Save
            }
        })?;
        Ok(DesktopChannelState {
            channel: Some(channel),
            packaged_channel: self.packaged_channel,
            changing: false,
            error: None,
        })
    }
}

impl DesktopChannelBridge for DesktopChannelFileBridge {
    fn get(&self) -> BridgeReply<DesktopChannelState> {
        let state = self.state();
        Box::pin(async move { state })
    }

    fn set(&self, channel: DesktopUpdateChannel) -> BridgeReply<DesktopChannelChangeResult> {
        let before = self.state();
        let result = if before.channel == Some(channel) && before.error.is_none() {
            DesktopChannelChangeResult::Unchanged {
                state: before.clone(),
            }
        } else {
            let changing = DesktopChannelState {
                changing: true,
                ..before.clone()
            };
            self.publish(changing);
            match self.save(channel) {
                Ok(state) => {
                    let kind = if before.channel == Some(channel) {
                        DesktopChannelChangeResult::Unchanged {
                            state: self.publish(state),
                        }
                    } else {
                        DesktopChannelChangeResult::Applied {
                            state: self.publish(state),
                        }
                    };
                    kind
                }
                Err(reason) => DesktopChannelChangeResult::Failed {
                    state: self.publish(before),
                    reason,
                },
            }
        };
        Box::pin(async move { result })
    }

    fn subscribe(&self, listener: Listener) -> Unsubscribe {
        let id = self.next_listener.get().saturating_add(1);
        self.next_listener.set(id);
        self.listeners.borrow_mut().push((id, listener));
        let listeners = unsafe {
            // The bridge is an Rc-owned UI-thread object. This raw pointer is
            // captured only in its own disposer and is never dereferenced after
            // the bridge itself is dropped because the disposer is dropped with
            // or before the source's bridge in the shell.
            &self.listeners as *const RefCell<Vec<(u64, Listener)>>
        };
        Box::new(move || {
            // SAFETY: see the capture contract above; GPUI shell objects are
            // confined to the UI thread and the disposer cannot outlive the Rc
            // bridge that owns this RefCell.
            unsafe { &*listeners }
                .borrow_mut()
                .retain(|(candidate, _)| *candidate != id);
        })
    }
}

/// Shared carrier constructor used by the GPUI shell.
pub fn channel_bridge(
    path: impl Into<PathBuf>,
    packaged_channel: DesktopUpdateChannel,
) -> Rc<dyn DesktopChannelBridge> {
    Rc::new(DesktopChannelFileBridge::new(path, packaged_channel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tempdir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dsh-channel-{name}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn save_preserves_unknown_fields_and_selects_channel() {
        let root = tempdir("preserve");
        let path = root.join("desktop/settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"other":true,"updates":{"allowTestAuthPopupWindow":true}}"#,
        )
        .unwrap();
        let bridge = DesktopChannelFileBridge::new(&path, DesktopUpdateChannel::Nightly);
        let state = bridge.save(DesktopUpdateChannel::Stable).unwrap();
        assert_eq!(state.channel, Some(DesktopUpdateChannel::Stable));
        let saved: Value =
            dsh_ui_prelude::serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(saved["other"], true);
        assert_eq!(saved["updates"]["allowTestAuthPopupWindow"], true);
        assert_eq!(saved["updates"]["channel"], "stable");
    }

    #[test]
    fn invalid_explicit_channel_suspends_selection() {
        let root = tempdir("invalid");
        let path = root.join("desktop/settings.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"updates":{"channel":"beta"}}"#).unwrap();
        let bridge = DesktopChannelFileBridge::new(&path, DesktopUpdateChannel::Nightly);
        let state = bridge.state();
        assert_eq!(state.channel, None);
        assert_eq!(state.error, Some(DesktopChannelError::Channel));
    }
}
