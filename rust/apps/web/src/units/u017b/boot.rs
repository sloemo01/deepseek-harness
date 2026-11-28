//! Browser/Desktop entry boot compatibility contract from `apps/web/src/main.ts`,
//! `src/preview.ts`, and `src/node-module-stub.ts`.
//!
//! The native product UI is GPUI, not the legacy browser bundle. These types
//! preserve the boot wire data, failure strings, injection ordering, transport
//! installation order, and preview locator that native shell adapters consume.

use std::fmt;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::webhost::security::inline_style_boot_error;

/// Exact browser failure for a missing root element.
pub const MISSING_ROOT_ERROR: &str = "web app: missing #root";
/// Exact Desktop readiness failure.
pub const MISSING_BOOT_READINESS_ERROR: &str = "desktop web: boot readiness is missing";
/// Exact Node-module browser stub failure.
pub const NODE_MODULE_BROWSER_ERROR: &str = "node:module is not available in the browser";
/// Exact preview image path prefix.
pub const PREVIEW_IMAGE_PREFIX: &str = "preview/";
/// WebWorker runtime base VFS image file name used by `src/preview.ts`.
pub const WORKER_IMAGE_FILE_NAME: &str = "vfs-image.tar.gz";
/// Exact worker name passed to the statically bundled preview worker.
pub const PREVIEW_WORKER_NAME: &str = "dsh-host";

/// Error value supplied to the boot failure reporter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBootError(pub String);

impl WebBootError {
    /// TypeScript `String(reason)` conversion semantics for non-Error reasons.
    pub fn from_unknown(reason: &str) -> Self {
        Self(reason.to_owned())
    }

    pub fn missing_root() -> Self {
        Self(MISSING_ROOT_ERROR.into())
    }

    pub fn missing_readiness() -> Self {
        Self(MISSING_BOOT_READINESS_ERROR.into())
    }

    pub fn script_load(src: &str) -> Self {
        Self(format!("desktop web: failed to load {src}"))
    }
}

impl fmt::Display for WebBootError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl std::error::Error for WebBootError {}

/// Document region a structured injection row lands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexInjectionPlacement {
    Head,
    Body,
}

/// One structured index injection row. Serde's externally tagged enum matches
/// the TypeScript discriminated object wire format exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum IndexInjection {
    #[serde(rename = "global")]
    Global { name: String, value: Value },
    #[serde(rename = "script")]
    Script {
        placement: IndexInjectionPlacement,
        text: String,
    },
    #[serde(rename = "script-src")]
    ScriptSrc {
        placement: IndexInjectionPlacement,
        src: String,
    },
    #[serde(rename = "script-preload")]
    ScriptPreload { src: String },
    #[serde(rename = "style")]
    Style { text: String },
    #[serde(rename = "html")]
    Html {
        placement: IndexInjectionPlacement,
        html: String,
    },
}

/// Transport globals established only after Desktop boot readiness returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopTransport {
    pub owns_host: bool,
    pub stream_base_url: String,
}

impl DesktopTransport {
    /// The Desktop branch always constructs `{ ownsHost: true, streamBaseUrl }`.
    pub fn host_owned(stream_base_url: impl Into<String>) -> Self {
        Self {
            owns_host: true,
            stream_base_url: stream_base_url.into(),
        }
    }
}

/// Ready payload returned by the Desktop private boot bridge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBootReady {
    pub injections: Vec<IndexInjection>,
    pub stream_base_url: String,
}

/// Platform-neutral effect of one injection row, in table order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum IndexInjectionEffect {
    AssignGlobal {
        name: String,
        value: Value,
    },
    InlineScript {
        placement: IndexInjectionPlacement,
        text: String,
    },
    LoadScript {
        placement: IndexInjectionPlacement,
        src: String,
    },
    PreloadSkipped {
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

impl IndexInjection {
    /// Project this row to the effect the page-side interpreter performs.
    pub fn effect(&self) -> IndexInjectionEffect {
        match self {
            Self::Global { name, value } => IndexInjectionEffect::AssignGlobal {
                name: name.clone(),
                value: value.clone(),
            },
            Self::Script { placement, text } => IndexInjectionEffect::InlineScript {
                placement: *placement,
                text: text.clone(),
            },
            Self::ScriptSrc { placement, src } => IndexInjectionEffect::LoadScript {
                placement: *placement,
                src: src.clone(),
            },
            Self::ScriptPreload { src } => {
                IndexInjectionEffect::PreloadSkipped { src: src.clone() }
            }
            Self::Style { text } => IndexInjectionEffect::Style { text: text.clone() },
            Self::Html { placement, html } => IndexInjectionEffect::Html {
                placement: *placement,
                html: html.clone(),
            },
        }
    }
}

/// Ordered effects of the complete boot injection table.
pub fn index_injection_effects(rows: &[IndexInjection]) -> Vec<IndexInjectionEffect> {
    rows.iter().map(IndexInjection::effect).collect()
}

/// Sink implemented by a browser-compatibility adapter or native boot test harness.
///
/// Methods are invoked strictly in table order. `load_script` is the only
/// asynchronous row; preload rows are advisory and deliberately skipped.
#[async_trait]
pub trait IndexInjectionSink {
    fn assign_global(&mut self, name: &str, value: Value);
    fn inline_script(&mut self, placement: IndexInjectionPlacement, text: &str);
    fn style(&mut self, text: &str);
    fn html(&mut self, placement: IndexInjectionPlacement, html: &str);
    async fn load_script(&mut self, src: &str) -> Result<(), WebBootError>;
}

/// Execute every injection row in table order.
pub async fn apply_index_injections<S: IndexInjectionSink + Send>(
    rows: &[IndexInjection],
    sink: &mut S,
) -> Result<(), WebBootError> {
    if let Some((row, bytes)) = rows
        .iter()
        .enumerate()
        .find_map(|(row, injection)| match injection {
            IndexInjection::Style { text } => Some((row, text.len())),
            _ => None,
        })
    {
        return Err(WebBootError(inline_style_boot_error(row, bytes)));
    }
    for row in rows {
        match row {
            IndexInjection::Global { name, value } => sink.assign_global(name, value.clone()),
            IndexInjection::Script { placement, text } => sink.inline_script(*placement, text),
            IndexInjection::ScriptSrc { src, .. } => sink.load_script(src).await?,
            IndexInjection::ScriptPreload { .. } => {}
            IndexInjection::Style { .. } => {
                unreachable!("inline styles rejected before application")
            }
            IndexInjection::Html { placement, html } => sink.html(*placement, html),
        }
    }
    Ok(())
}

/// State machine for the Desktop readiness gate. Row progress includes inline
/// rows as well as external scripts, matching `applyIndexInjections` order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopBootGate {
    Pending,
    Applying { completed: usize, total: usize },
    Resolved,
    Rejected(String),
}

impl DesktopBootGate {
    /// Begin applying the exact ordered injection table.
    ///
    /// Product styles are compile-time external assets. A legacy runtime `style`
    /// row is a security-contract violation, so the gate rejects before any row
    /// is applied instead of executing part of a poisoned table.
    pub fn begin(ready: &DesktopBootReady) -> (Self, Vec<IndexInjectionEffect>) {
        if let Some((row, bytes)) =
            ready
                .injections
                .iter()
                .enumerate()
                .find_map(|(row, injection)| match injection {
                    IndexInjection::Style { text } => Some((row, text.len())),
                    _ => None,
                })
        {
            return (
                Self::Rejected(inline_style_boot_error(row, bytes)),
                Vec::new(),
            );
        }
        let effects = index_injection_effects(&ready.injections);
        (
            Self::Applying {
                completed: 0,
                total: effects.len(),
            },
            effects,
        )
    }

    pub fn row_completed(&mut self) {
        if let Self::Applying { completed, total } = self {
            *completed += 1;
            if *completed >= *total {
                *self = Self::Resolved;
            }
        }
    }

    /// Compatibility wrapper for adapters that count only external script loads.
    pub fn script_loaded(&mut self, total: usize) {
        if let Self::Applying { completed, .. } = self {
            *completed += 1;
            if *completed >= total {
                *self = Self::Resolved;
            }
        }
    }

    pub fn script_failed(&mut self, src: &str) {
        if matches!(self, Self::Applying { .. }) {
            *self = Self::Rejected(WebBootError::script_load(src).0);
        }
    }

    pub fn reject(&mut self, error: impl fmt::Display) {
        if matches!(self, Self::Applying { .. } | Self::Pending) {
            *self = Self::Rejected(error.to_string());
        }
    }
}

/// Ordered plan produced when `desktop.ready()` settles. The transport global
/// is installed before interpreting injections; only then may readiness resolve.
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopBootPlan {
    pub transport: DesktopTransport,
    pub effects: Vec<IndexInjectionEffect>,
}

impl DesktopBootPlan {
    pub fn new(ready: &DesktopBootReady) -> Self {
        Self {
            transport: DesktopTransport::host_owned(ready.stream_base_url.clone()),
            effects: index_injection_effects(&ready.injections),
        }
    }
}

/// Select Web startup behavior. Browser mode throws synchronous boot failures;
/// Desktop mode reports them to the private Host bridge instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebEntryMode {
    Browser,
    DesktopBridge,
}

/// Result of the synchronous root lookup in the entry module.
pub fn require_root_element(root_present: bool) -> Result<(), WebBootError> {
    if root_present {
        Ok(())
    } else {
        Err(WebBootError::missing_root())
    }
}

/// Result of the Desktop readiness global lookup.
pub fn require_boot_readiness(readiness_present: bool) -> Result<(), WebBootError> {
    if readiness_present {
        Ok(())
    } else {
        Err(WebBootError::missing_readiness())
    }
}

/// Effect produced by the entry module's `reportFailure` closure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BootFailureEffect {
    /// Browser mode rethrows the original reason; the string is only diagnostic storage.
    Throw(String),
    /// Desktop mode reports the extracted message to `dshDesktopBoot.failed`.
    ReportDesktop(String),
}

/// Apply the mode-dependent failure branch. Rust callers pass the display form
/// of their original error/value; Error extraction happens before this boundary.
pub fn report_failure_effect(mode: WebEntryMode, message: impl Into<String>) -> BootFailureEffect {
    match boot_failure_disposition(mode) {
        BootFailureDisposition::Throw => BootFailureEffect::Throw(message.into()),
        BootFailureDisposition::ReportToDesktop => BootFailureEffect::ReportDesktop(message.into()),
    }
}

/// Type-only peer for the vendored loader. The browser stub has no values.
pub enum LoadHookContext {}

/// Synchronous facts the entry module observes before constructing/running the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebEntryBootFacts {
    pub root_present: bool,
    pub desktop_bridge_present: bool,
    pub boot_readiness_present: bool,
}

/// Validate the synchronous entry contract in source order: `#root` first,
/// then Desktop boot readiness. Browser mode has no readiness requirement.
pub fn validate_entry_boot(facts: WebEntryBootFacts) -> Result<WebEntryMode, WebBootError> {
    require_root_element(facts.root_present)?;
    if facts.desktop_bridge_present {
        require_boot_readiness(facts.boot_readiness_present)?;
        Ok(WebEntryMode::DesktopBridge)
    } else {
        Ok(WebEntryMode::Browser)
    }
}

/// How `reportFailure` handles a reason for the selected entry mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootFailureDisposition {
    /// Browser mode rethrows the original reason.
    Throw,
    /// Desktop mode sends the extracted error message to `dshDesktopBoot.failed`.
    ReportToDesktop,
}

pub fn boot_failure_disposition(mode: WebEntryMode) -> BootFailureDisposition {
    match mode {
        WebEntryMode::Browser => BootFailureDisposition::Throw,
        WebEntryMode::DesktopBridge => BootFailureDisposition::ReportToDesktop,
    }
}

/// Pre-Cordis worker preview bootstrap facts. `chooseWorkerHostSource` may
/// asynchronously produce overlays; `connectWorkerHost` then receives this
/// exact image and the fixed worker name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerPreviewBootstrap {
    pub image: String,
    pub worker_name: &'static str,
    pub overlays: Vec<String>,
}

impl WorkerPreviewBootstrap {
    pub fn with_overlays(overlays: Vec<String>) -> Self {
        Self {
            image: preview_default_image(),
            worker_name: PREVIEW_WORKER_NAME,
            overlays,
        }
    }
}

pub fn worker_preview_bootstrap() -> WorkerPreviewBootstrap {
    WorkerPreviewBootstrap::with_overlays(Vec::new())
}

/// Construct the preview runtime locator exactly as the preview bootstrap does.
pub fn preview_image_path(image_file_name: &str) -> String {
    format!("{PREVIEW_IMAGE_PREFIX}{image_file_name}")
}

/// The exact `image` value computed by `src/preview.ts`.
pub fn preview_default_image() -> String {
    preview_image_path(WORKER_IMAGE_FILE_NAME)
}

/// Browser Node-module stand-in: reaching this function is always a bug and
/// must fail loud rather than emulate module loading.
pub fn create_node_module_stub_error() -> WebBootError {
    WebBootError(NODE_MODULE_BROWSER_ERROR.into())
}

/// TypeScript `createRequire`: it never returns.
pub fn create_require() -> ! {
    panic!("{NODE_MODULE_BROWSER_ERROR}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injection_wire_shape_and_effect_order_are_exact() {
        let rows = vec![
            IndexInjection::Global {
                name: "x".into(),
                value: Value::Bool(true),
            },
            IndexInjection::ScriptPreload { src: "a".into() },
            IndexInjection::ScriptSrc {
                placement: IndexInjectionPlacement::Head,
                src: "b".into(),
            },
        ];
        let encoded = serde_json::to_value(&rows[1]).unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({"kind":"script-preload","src":"a"})
        );
        let effects = index_injection_effects(&rows);
        assert!(matches!(
            effects[0],
            IndexInjectionEffect::AssignGlobal { .. }
        ));
        assert_eq!(
            effects[1],
            IndexInjectionEffect::PreloadSkipped { src: "a".into() }
        );
        assert!(matches!(
            effects[2],
            IndexInjectionEffect::LoadScript { .. }
        ));
    }

    #[test]
    fn desktop_plan_installs_transport_before_effects() {
        let ready = DesktopBootReady {
            injections: vec![IndexInjection::Html {
                placement: IndexInjectionPlacement::Body,
                html: "<span></span>".into(),
            }],
            stream_base_url: "/stream".into(),
        };
        let plan = DesktopBootPlan::new(&ready);
        assert_eq!(plan.transport, DesktopTransport::host_owned("/stream"));
        assert_eq!(plan.effects.len(), 1);
    }

    #[test]
    fn gate_resolves_after_every_row_and_failure_is_exact() {
        let ready = DesktopBootReady {
            injections: vec![
                IndexInjection::Html {
                    placement: IndexInjectionPlacement::Head,
                    html: "<meta name=\"x\">".into(),
                },
                IndexInjection::ScriptSrc {
                    placement: IndexInjectionPlacement::Head,
                    src: "x".into(),
                },
            ],
            stream_base_url: "/stream".into(),
        };
        let (mut gate, effects) = DesktopBootGate::begin(&ready);
        assert_eq!(effects.len(), 2);
        gate.row_completed();
        assert!(matches!(
            gate,
            DesktopBootGate::Applying {
                completed: 1,
                total: 2
            }
        ));
        gate.script_failed("x");
        assert_eq!(
            gate,
            DesktopBootGate::Rejected("desktop web: failed to load x".into())
        );
    }

    #[test]
    fn interpreter_rejects_inline_style_before_any_sink_effect() {
        struct Sink {
            effects: Vec<&'static str>,
        }

        #[dsh_prelude::async_trait]
        impl IndexInjectionSink for Sink {
            fn assign_global(&mut self, _: &str, _: Value) {
                self.effects.push("global");
            }
            fn inline_script(&mut self, _: IndexInjectionPlacement, _: &str) {
                self.effects.push("script");
            }
            fn style(&mut self, _: &str) {
                self.effects.push("style");
            }
            fn html(&mut self, _: IndexInjectionPlacement, _: &str) {
                self.effects.push("html");
            }
            async fn load_script(&mut self, _: &str) -> Result<(), WebBootError> {
                self.effects.push("load");
                Ok(())
            }
        }

        let rows = [
            IndexInjection::Global {
                name: "x".into(),
                value: Value::Bool(true),
            },
            IndexInjection::Style {
                text: "body{}".into(),
            },
        ];
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut sink = Sink { effects: Vec::new() };
            let error = apply_index_injections(&rows, &mut sink).await.unwrap_err();
            assert_eq!(
                error.to_string(),
                "web boot: inline style injection row 1 is forbidden (6 bytes); declare the stylesheet in the external CSS artifact"
            );
            assert!(sink.effects.is_empty());
        });
    }

    #[test]
    fn gate_rejects_inline_style_before_applying_any_row() {
        let ready = DesktopBootReady {
            injections: vec![
                IndexInjection::Global {
                    name: "x".into(),
                    value: Value::Bool(true),
                },
                IndexInjection::Style {
                    text: "body{}".into(),
                },
            ],
            stream_base_url: "/stream".into(),
        };
        let (gate, effects) = DesktopBootGate::begin(&ready);
        assert!(effects.is_empty());
        assert_eq!(
            gate,
            DesktopBootGate::Rejected(
                "web boot: inline style injection row 1 is forbidden (6 bytes); declare the stylesheet in the external CSS artifact"
                    .into()
            )
        );
    }

    #[test]
    fn preview_and_node_stub_constants_are_exact() {
        assert_eq!(preview_default_image(), "preview/vfs-image.tar.gz");
        assert_eq!(
            create_node_module_stub_error().to_string(),
            "node:module is not available in the browser"
        );
    }
}
