//! Platform document/window surface consumed by the iframe realm.
//!
//! The TypeScript implementation runs inside a browser page. Native GPUI has
//! no DOM, so this module declares the exact platform operations the realm
//! state machine depends on. A browser/WASM adapter implements them over the
//! real same-origin iframe; native hosts may supply a compatible confined
//! engine. The realm logic itself stays platform-neutral.

use std::rc::Rc;

use super::error::Cause;

/// Opaque exposed binding value. The realm never inspects bindings; it only
/// installs them by reference identity, mirroring shared JavaScript objects.
pub type ExposedValue = Rc<dyn std::any::Any>;

/// Payload of the realm window's `error` event, mirroring `ErrorEvent`.
pub struct WindowErrorEvent {
    /// Script URL the error originated from, matching `event.filename`.
    pub filename: Option<String>,
    /// Message used as cause when no error object exists.
    pub message: String,
    /// Thrown error object when the host reported one.
    pub error: Option<Cause>,
}

/// The iframe's global object, mirroring the consumed `Window` surface.
pub trait WindowDom: Clone {
    /// `name in window`, including inherited global bindings.
    fn has_binding(&self, name: &str) -> bool;
    /// `Object.isExtensible(window)`.
    fn is_extensible(&self) -> bool;
    /// Install one binding with the exact descriptor the TypeScript
    /// implementation uses: enumerable, not writable, not configurable.
    /// Failure of any installation rejects the whole expose operation.
    fn define_exposed_binding(&self, name: &str, value: ExposedValue) -> Result<(), Cause>;
    /// Subscribe to window `error` events; returns the removal key.
    /// Listeners are not once-only, matching `window.addEventListener`.
    fn add_error_listener(&self, listener: Rc<dyn Fn(WindowErrorEvent)>) -> u64;
    fn remove_error_listener(&self, key: u64);
}

/// One classic script carrier element inside the realm document.
pub trait ScriptElementDom: Clone {
    fn set_async(&self, value: bool);
    fn set_src(&self, src: &str);
    /// The resolved absolute `src` the host would load, matching the
    /// reflected IDL attribute used by error-event filename comparison.
    fn resolved_src(&self) -> String;
    /// Detach the carrier from its document; cannot fail, matching
    /// `element.remove()` behavior relied on by settlement.
    fn remove(&self);
    /// Returns whether the element is still attached, mirroring `isConnected`.
    fn is_connected(&self) -> bool;
    /// Once-semantics `load` subscription; returns the removal key.
    fn add_load_listener(&self, listener: Rc<dyn Fn()>) -> u64;
    fn remove_load_listener(&self, key: u64);
    /// Once-semantics error subscription carrying the host event as an opaque
    /// cause; returns the removal key.
    fn add_error_listener(&self, listener: Rc<dyn Fn(Cause)>) -> u64;
    fn remove_error_listener(&self, key: u64);
}

/// The iframe's own document, mirroring the consumed `Document` surface.
pub trait DocumentDom: Clone {
    type Script: ScriptElementDom;

    fn set_title(&self, title: &str);
    fn create_script_element(&self) -> Self::Script;
    /// `document.head.append(element)`; host refusal propagates as cause.
    fn append_to_head(&self, script: &Self::Script) -> Result<(), Cause>;
}

/// The iframe element itself, mirroring the consumed `HTMLIFrameElement` surface.
pub trait FrameDom: Clone {
    type Window: WindowDom;
    type Document: DocumentDom;

    fn set_hidden(&self, hidden: bool);
    fn set_tab_index(&self, index: i32);
    fn set_aria_hidden(&self, value: &str);
    fn set_name(&self, name: &str);
    fn set_title(&self, title: &str);
    fn set_data_realm(&self, realm: &str);
    /// Null while the initial about:blank document is unavailable.
    fn content_window(&self) -> Option<Self::Window>;
    fn content_document(&self) -> Option<Self::Document>;
    /// `frame.remove()`; host refusal propagates as the disposal cause.
    fn remove(&self) -> Result<(), Cause>;
}

/// The owning page document supplying mount points and the script URL base.
pub trait PageDocumentDom: Clone {
    type Frame: FrameDom;

    /// `document.baseURI`, the resolution base for script URLs.
    fn base_uri(&self) -> String;
    fn create_iframe(&self) -> Self::Frame;
    /// `document.body.append(frame)`; host refusal propagates as cause.
    fn append_to_body(&self, frame: &Self::Frame) -> Result<(), Cause>;
}
