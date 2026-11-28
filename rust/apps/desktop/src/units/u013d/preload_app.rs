//! Origin-scoped product operations exposed by the native shell.
//!
//! The TypeScript preload is a browser bridge. In the native rewrite this module
//! preserves the exact channel names, argument order and subscription semantics
//! behind an IPC adapter; GPUI focus/document adapters supply frame ownership.

use std::sync::Arc;

use dsh_prelude::{anyhow::Result, async_trait, serde_json::Value};

use super::ipc::DESKTOP_IPC;

/// Shell IPC transport. Channel payloads use the exact TypeScript wire order in `args`.
#[async_trait]
pub trait DesktopIpcTransport: Send + Sync {
    async fn invoke(&self, channel: &str, args: &[Value]) -> Result<Value>;
    fn send(&self, channel: &str, args: &[Value]);
    fn subscribe(
        &self,
        channel: &str,
        listener: Arc<dyn Fn(Value) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;
}

pub struct DesktopProductApi {
    transport: Arc<dyn DesktopIpcTransport>,
}

impl DesktopProductApi {
    pub fn new(transport: Arc<dyn DesktopIpcTransport>) -> Self {
        Self { transport }
    }

    pub async fn file_save(&self, request: Value) -> Result<Value> {
        self.transport
            .invoke(DESKTOP_IPC.file_save, &[request])
            .await
    }

    pub async fn clipboard_image_read(&self, url: &str) -> Result<Value> {
        self.transport
            .invoke(
                DESKTOP_IPC.clipboard_image_read,
                &[Value::String(url.into())],
            )
            .await
    }

    pub async fn file_drag_prepare(&self, source: Value, request_id: &str) -> Result<Value> {
        self.transport
            .invoke(
                DESKTOP_IPC.file_drag_prepare,
                &[source, Value::String(request_id.into())],
            )
            .await
    }

    pub fn file_drag_cancel(&self, request_id: &str) {
        // Main-process shutdown cancels remaining preparations; failures are intentionally contained.
        let transport = Arc::clone(&self.transport);
        let request_id = request_id.to_owned();
        dsh_prelude::tokio::spawn(async move {
            let _ = transport
                .invoke(DESKTOP_IPC.file_drag_cancel, &[Value::String(request_id)])
                .await;
        });
    }

    pub async fn file_drag_start(&self, handle: &str) -> Result<bool> {
        Ok(self
            .transport
            .invoke(DESKTOP_IPC.file_drag_start, &[Value::String(handle.into())])
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    pub fn file_drag_release(&self, handle: &str) {
        let transport = Arc::clone(&self.transport);
        let handle = handle.to_owned();
        dsh_prelude::tokio::spawn(async move {
            let _ = transport
                .invoke(DESKTOP_IPC.file_drag_release, &[Value::String(handle)])
                .await;
        });
    }

    pub async fn device_info(&self) -> Result<String> {
        Ok(self
            .transport
            .invoke(DESKTOP_IPC.device_info, &[])
            .await?
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    pub async fn shortcuts_close_window(&self, revision: u64) -> Result<()> {
        self.transport
            .invoke(DESKTOP_IPC.shortcuts_close_window, &[Value::from(revision)])
            .await?;
        Ok(())
    }

    pub async fn shortcuts_get(&self, definitions: Value) -> Result<Value> {
        self.transport
            .invoke(DESKTOP_IPC.shortcuts_get, &[definitions])
            .await
    }

    pub async fn shortcuts_edit(&self, edit: Value, revision: u64) -> Result<Value> {
        self.transport
            .invoke(DESKTOP_IPC.shortcuts_edit, &[edit, Value::from(revision)])
            .await
    }

    pub async fn shortcuts_recording(&self, active: bool) -> Result<()> {
        self.transport
            .invoke(DESKTOP_IPC.shortcuts_recording, &[Value::Bool(active)])
            .await?;
        Ok(())
    }

    pub fn subscribe_shortcuts_changed(
        &self,
        listener: Arc<dyn Fn(Value) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send> {
        self.transport
            .subscribe(DESKTOP_IPC.shortcuts_changed, listener)
    }

    pub async fn updates_channel_get(&self) -> Result<Value> {
        self.transport
            .invoke(DESKTOP_IPC.updates_channel_get, &[])
            .await
    }

    pub async fn updates_channel_set(&self, channel: &str) -> Result<Value> {
        self.transport
            .invoke(
                DESKTOP_IPC.updates_channel_set,
                &[Value::String(channel.into())],
            )
            .await
    }

    pub fn subscribe_updates_channel(
        &self,
        listener: Arc<dyn Fn(Value) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send> {
        self.transport
            .subscribe(DESKTOP_IPC.updates_channel_changed, listener)
    }

    pub async fn updates_status(&self) -> Result<Value> {
        self.transport.invoke(DESKTOP_IPC.updates_status, &[]).await
    }

    pub async fn updates_open(&self) -> Result<()> {
        self.transport.invoke(DESKTOP_IPC.updates_open, &[]).await?;
        Ok(())
    }

    pub fn subscribe_updates(
        &self,
        listener: Arc<dyn Fn(Value) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send> {
        self.transport
            .subscribe(DESKTOP_IPC.updates_presentation, listener)
    }
}

/// Construct the complete product API object over a shell transport. The native
/// shell installs it only for a top-level `dsh-app://app` document; other frames
/// receive only `protocolVersion: 1` in the oracle.
pub fn create_product_api(transport: Arc<dyn DesktopIpcTransport>) -> DesktopProductApi {
    DesktopProductApi::new(transport)
}

/// Active embed facts supplied by the native focus owner. `kind` is `iframe` or
/// `webview`, connected means the element remains attached to the active window.
/// The marker flags correspond to `data-sidebar-browser-frame` and
/// `data-html-preview` in the browser oracle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedEmbed {
    pub kind: String,
    pub frame_name: String,
    pub connected: bool,
    pub sidebar_browser_frame: bool,
    pub html_preview: bool,
}

/// Frame-targeted keyboard input is delivered only when the focused embed is the
/// allowed browser/html-preview frame and its nonempty name matches exactly.
pub fn should_deliver_shortcut_input(
    input_kind: &str,
    input_frame_name: &str,
    focused: Option<&FocusedEmbed>,
) -> bool {
    if !matches!(input_kind, "iframe" | "webview") {
        return true;
    }
    let Some(focused) = focused else {
        return false;
    };
    let allowed = if input_kind == "iframe" {
        focused.sidebar_browser_frame || focused.html_preview
    } else {
        focused.sidebar_browser_frame
    };
    focused.connected
        && allowed
        && focused.kind == input_kind
        && !input_frame_name.is_empty()
        && focused.frame_name == input_frame_name
}

/// Subscribe to shortcut input with the oracle's iframe/webview focus filtering.
pub fn subscribe_shortcut_input(
    transport: Arc<dyn DesktopIpcTransport>,
    focused_embed: Arc<dyn Fn() -> Option<FocusedEmbed> + Send + Sync>,
    listener: Arc<dyn Fn(Value) + Send + Sync>,
) -> Box<dyn FnOnce() + Send> {
    transport.subscribe(
        DESKTOP_IPC.shortcuts_input,
        Arc::new(move |value| {
            let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
            let frame_name = value.get("frameName").and_then(Value::as_str).unwrap_or("");
            if should_deliver_shortcut_input(kind, frame_name, focused_embed().as_ref()) {
                listener(value);
            }
        }),
    )
}

/// Boot/document bridge operations installed only for `dsh-app://app` by the shell owner.
pub struct DesktopAppBridge {
    transport: Arc<dyn DesktopIpcTransport>,
}

impl DesktopAppBridge {
    pub fn new(transport: Arc<dyn DesktopIpcTransport>) -> Self {
        Self { transport }
    }
    pub async fn onboarding_has_api_key(&self) -> Result<bool> {
        Ok(self
            .transport
            .invoke(DESKTOP_IPC.onboarding_api_key, &[])
            .await?
            .as_bool()
            .unwrap_or(false))
    }
    pub fn onboarding_set_active(&self, active: bool) {
        self.transport
            .send(DESKTOP_IPC.onboarding_active, &[Value::Bool(active)]);
    }
    pub async fn directory_pick(&self) -> Result<Option<String>> {
        Ok(self
            .transport
            .invoke(DESKTOP_IPC.directory_pick, &[])
            .await?
            .as_str()
            .map(str::to_owned))
    }
    pub async fn boot_ready(&self) -> Result<Value> {
        self.transport.invoke(DESKTOP_IPC.boot, &[]).await
    }
    pub async fn boot_failed(&self, message: &str) -> Result<()> {
        self.transport
            .invoke(DESKTOP_IPC.boot_failed, &[Value::String(message.into())])
            .await?;
        Ok(())
    }
    pub async fn locale_bootstrap(&self) -> Result<Value> {
        self.transport
            .invoke(DESKTOP_IPC.locale_bootstrap, &[])
            .await
    }
    pub fn locale_changed(&self, locale: &str) {
        self.transport
            .send(DESKTOP_IPC.locale_changed, &[Value::String(locale.into())]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_frame_targeted_shortcuts() {
        let focused = FocusedEmbed {
            kind: "iframe".into(),
            frame_name: "preview".into(),
            connected: true,
            sidebar_browser_frame: true,
            html_preview: false,
        };
        assert!(should_deliver_shortcut_input("main", "", None));
        assert!(should_deliver_shortcut_input(
            "iframe",
            "preview",
            Some(&focused)
        ));
        assert!(!should_deliver_shortcut_input(
            "iframe",
            "other",
            Some(&focused)
        ));
        assert!(!should_deliver_shortcut_input(
            "webview",
            "preview",
            Some(&focused)
        ));
        assert!(!should_deliver_shortcut_input("iframe", "", Some(&focused)));
    }
}
