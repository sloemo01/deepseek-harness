//! Page-side client behavior owned by this unit: boot index injections and the
//! read-only text viewer's platform-neutral presentation state.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::NodeError;

/// Document region a rendered row lands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexInjectionPlacement {
    Head,
    Body,
}

/// One structured index injection row. Serde representation is exactly the
/// wire/payload shape of the TypeScript union.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum IndexInjection {
    Global {
        name: String,
        value: Value,
    },
    Script {
        placement: IndexInjectionPlacement,
        text: String,
    },
    ScriptSrc {
        placement: IndexInjectionPlacement,
        src: String,
    },
    ScriptPreload {
        src: String,
    },
    Style {
        text: String,
    },
    Html {
        placement: IndexInjectionPlacement,
        html: String,
    },
}

/// Platform-neutral page document the interpreter mutates. A GPUI/native boot
/// adapter consumes these ordered facts instead of a DOM.
#[derive(Debug, Default)]
pub struct IndexInjectionPage {
    pub globals: BTreeMap<String, Value>,
    pub head_scripts: Vec<String>,
    pub body_scripts: Vec<String>,
    pub head_styles: Vec<String>,
    pub head_html: Vec<String>,
    pub body_html: Vec<String>,
}

/// Executes scripts through the page owner's asset/script transport. Inline
/// rows and external rows share one ordering boundary, as the document does.
#[async_trait]
pub trait ScriptLoader: Send + Sync {
    async fn load_script(&self, src: &str) -> Result<(), NodeError>;
    async fn execute_inline_script(
        &self,
        text: &str,
        placement: IndexInjectionPlacement,
    ) -> Result<(), NodeError>;
}

/// Execute every row in table order. Script preload rows are advisory and
/// skipped exactly as in the worker page; external scripts are awaited before
/// later rows run.
pub async fn apply_index_injections(
    rows: &[IndexInjection],
    page: &mut IndexInjectionPage,
    load_script: &Arc<dyn ScriptLoader>,
) -> Result<(), NodeError> {
    for row in rows {
        match row {
            IndexInjection::Global { name, value } => {
                page.globals.insert(name.clone(), value.clone());
            }
            IndexInjection::Script { placement, text } => {
                match placement {
                    IndexInjectionPlacement::Head => page.head_scripts.push(text.clone()),
                    IndexInjectionPlacement::Body => page.body_scripts.push(text.clone()),
                }
                load_script.execute_inline_script(text, *placement).await?;
            }
            IndexInjection::ScriptSrc { src, .. } => load_script.load_script(src).await?,
            IndexInjection::ScriptPreload { .. } => {}
            IndexInjection::Style { text } => page.head_styles.push(text.clone()),
            IndexInjection::Html { placement, html } => match placement {
                IndexInjectionPlacement::Head => page.head_html.push(html.clone()),
                IndexInjectionPlacement::Body => page.body_html.push(html.clone()),
            },
        }
    }
    Ok(())
}

/// Exact stylesheet the browser viewer installs once. Kept verbatim because
/// spacing, typography, color fallbacks, backdrop, and keyboard-modal structure
/// are externally visible behavior.
pub const TEXT_VIEWER_STYLE: &str = r#"
  [data-preview-text-viewer] {
    width: min(960px, calc(100vw - 32px));
    height: min(720px, calc(100dvh - 32px));
    padding: 0;
    box-sizing: border-box;
    border: 1px solid var(--dsw-alias-border-l2, rgb(0 0 0 / 10%));
    border-radius: var(--dsw-radius-lg, 16px);
    color: var(--dsw-alias-label-primary, #0f1115);
    background: var(--dsw-alias-bg-base, #fff);
    font-family: var(--dsw-font-family, inherit);
  }
  [data-preview-text-viewer][open] { display: flex; flex-direction: column; }
  [data-preview-text-viewer]::backdrop { background: rgb(0 0 0 / 32%); }
  [data-preview-text-viewer] header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--dsw-alias-border-l1, rgb(0 0 0 / 6%));
  }
  [data-preview-text-viewer] h2 {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    font-size: 14px;
    line-height: 22px;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  [data-preview-text-viewer] button {
    height: 28px;
    padding: 0 12px;
    border: 1px solid var(--dsw-alias-border-l2, rgb(0 0 0 / 10%));
    border-radius: var(--dsw-radius-sm, 8px);
    color: inherit;
    background: transparent;
    font: inherit;
    cursor: pointer;
  }
  [data-preview-text-viewer] pre {
    flex: 1;
    margin: 0;
    padding: 16px;
    overflow: auto;
    background: var(--dsw-alias-markdown-code-block, transparent);
    font: 13px/20px ui-monospace, SFMono-Regular, Menlo, monospace;
    white-space: pre;
  }
"#;

/// Close button copy, exactly as the oracle. The worker preview source is not
/// localized; localization must not invent divergent copy.
pub const TEXT_VIEWER_CLOSE_COPY: &str = "Close";

/// State of the singleton modal viewer.
#[derive(Debug, Clone, PartialEq)]
pub struct TextViewerState {
    pub open: bool,
    pub path: String,
    pub text: String,
    /// Escape/Tab remain in the top-layer dialog rather than reaching app-wide
    /// document listeners.
    pub stops_keydown_propagation: bool,
    /// Native modal-dialog Escape closes the viewer.
    pub close_on_escape: bool,
    /// Width formula: min(960px, viewport width - 32px).
    pub max_width: f32,
    /// Height formula: min(720px, viewport height - 32px).
    pub max_height: f32,
    pub border_radius: f32,
    pub backdrop_alpha: f32,
}

impl Default for TextViewerState {
    fn default() -> Self {
        Self {
            open: false,
            path: String::new(),
            text: String::new(),
            stops_keydown_propagation: true,
            close_on_escape: true,
            max_width: 960.0,
            max_height: 720.0,
            border_radius: 16.0,
            backdrop_alpha: 0.32,
        }
    }
}

impl TextViewerState {
    /// Pixel geometry for one viewport, matching the CSS `min()` pair.
    pub fn geometry(&self, viewport_width: f32, viewport_height: f32) -> (f32, f32) {
        (
            self.max_width.min((viewport_width - 32.0).max(0.0)),
            self.max_height.min((viewport_height - 32.0).max(0.0)),
        )
    }
}

static VIEWER: OnceLock<RwLock<TextViewerState>> = OnceLock::new();

fn viewer() -> &'static RwLock<TextViewerState> {
    VIEWER.get_or_init(|| RwLock::new(TextViewerState::default()))
}

/// Show one file in the modal viewer, replacing any file it already shows.
pub fn show_text_viewer(path: impl Into<String>, text: impl Into<String>) {
    let mut state = viewer().write().expect("text viewer state poisoned");
    state.path = path.into();
    state.text = text.into();
    state.open = true;
}

/// Close the singleton modal, retaining its content exactly like a closed DOM dialog.
pub fn close_text_viewer() {
    viewer().write().expect("text viewer state poisoned").open = false;
}

pub fn text_viewer_state() -> TextViewerState {
    viewer().read().expect("text viewer state poisoned").clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Loader;
    #[async_trait]
    impl ScriptLoader for Loader {
        async fn load_script(&self, _src: &str) -> Result<(), NodeError> {
            Ok(())
        }
        async fn execute_inline_script(
            &self,
            _text: &str,
            _placement: IndexInjectionPlacement,
        ) -> Result<(), NodeError> {
            Ok(())
        }
    }

    #[test]
    fn injections_apply_in_order_and_skip_preloads() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let rows = vec![
                IndexInjection::Global {
                    name: "x".into(),
                    value: Value::from(1),
                },
                IndexInjection::ScriptPreload { src: "skip".into() },
                IndexInjection::Style { text: "s".into() },
                IndexInjection::Html {
                    placement: IndexInjectionPlacement::Body,
                    html: "<b/>".into(),
                },
            ];
            let mut page = IndexInjectionPage::default();
            let loader: Arc<dyn ScriptLoader> = Arc::new(Loader);
            apply_index_injections(&rows, &mut page, &loader)
                .await
                .unwrap();
            assert_eq!(page.globals["x"], 1);
            assert_eq!(page.head_styles, ["s"]);
            assert_eq!(page.body_html, ["<b/>"]);
        });
    }

    struct RecordingLoader {
        events: Arc<std::sync::Mutex<Vec<String>>>,
    }
    #[async_trait]
    impl ScriptLoader for RecordingLoader {
        async fn load_script(&self, src: &str) -> Result<(), NodeError> {
            self.events.lock().unwrap().push(format!("external:{src}"));
            Ok(())
        }
        async fn execute_inline_script(
            &self,
            text: &str,
            _placement: IndexInjectionPlacement,
        ) -> Result<(), NodeError> {
            self.events.lock().unwrap().push(format!("inline:{text}"));
            Ok(())
        }
    }

    #[test]
    fn scripts_execute_in_table_order() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let events = Arc::new(std::sync::Mutex::new(Vec::new()));
            let loader: Arc<dyn ScriptLoader> = Arc::new(RecordingLoader {
                events: events.clone(),
            });
            let rows = vec![
                IndexInjection::Script {
                    placement: IndexInjectionPlacement::Head,
                    text: "one".into(),
                },
                IndexInjection::ScriptSrc {
                    placement: IndexInjectionPlacement::Head,
                    src: "asset.js".into(),
                },
                IndexInjection::Script {
                    placement: IndexInjectionPlacement::Body,
                    text: "two".into(),
                },
            ];
            let mut page = IndexInjectionPage::default();
            apply_index_injections(&rows, &mut page, &loader)
                .await
                .unwrap();
            assert_eq!(
                events.lock().unwrap().as_slice(),
                ["inline:one", "external:asset.js", "inline:two"]
            );
            assert_eq!(page.head_scripts, ["one"]);
            assert_eq!(page.body_scripts, ["two"]);
        });
    }

    #[test]
    fn viewer_replaces_content_and_geometry_matches_css() {
        show_text_viewer("/a.txt", "one");
        show_text_viewer("/b.txt", "two");
        let state = text_viewer_state();
        assert!(state.open);
        assert_eq!(state.path, "/b.txt");
        assert_eq!(state.text, "two");
        assert_eq!(state.geometry(1200.0, 900.0), (960.0, 720.0));
        assert_eq!(state.geometry(500.0, 500.0), (468.0, 468.0));
        close_text_viewer();
        assert!(!text_viewer_state().open);
    }
}
