//! Same-origin iframe implementation of the direct-reference ScriptRealm
//! interface, ported behavior-exactly from `src/client/iframe.ts`.
//!
//! The state machine is platform-neutral: every browser primitive reaches it
//! through the [`super::dom`] traits, so a browser/WASM adapter can back the
//! identical logic while native hosts supply a compatible confined engine.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::{Rc, Weak},
};

use dsh_prelude::futures::channel::oneshot;

use super::{
    ScriptRealmId, ScriptRealmScript,
    dom::{DocumentDom, ExposedValue, FrameDom, PageDocumentDom, ScriptElementDom, WindowDom},
    error::{Cause, ScriptRealmError, Stage},
    signal::AbortSignal,
    url::resolve_url,
};

/// Global names the host environment reserves, in the source's exact set.
const RESERVED_BINDINGS: [&str; 7] = [
    "window",
    "document",
    "parent",
    "top",
    "self",
    "globalThis",
    "location",
];

/// Instance identity and lifetime cancellation supplied by the creating owner.
pub struct ScriptRealmCreateOptions {
    pub id: ScriptRealmId,
    pub signal: AbortSignal,
}

/// Format matching `JSON.stringify` for the string values used in diagnostics.
fn json_string(value: &str) -> String {
    format!("{value:?}")
}

struct RealmInner<P: PageDocumentDom> {
    id: ScriptRealmId,
    frame: P::Frame,
    window: <P::Frame as FrameDom>::Window,
    document: <P::Frame as FrameDom>::Document,
    page_document: P,
    signal: AbortSignal,
    abort_key: Cell<u64>,
    closed: Cell<bool>,
    disposal: RefCell<Option<Result<(), Rc<ScriptRealmError>>>>,
    pending: RefCell<HashMap<u64, Rc<dyn Fn()>>>,
    next_pending: Cell<u64>,
}

/// An isolated global environment sharing ordinary references with its
/// owning page.
pub struct IFrameScriptRealm<P: PageDocumentDom> {
    inner: Rc<RealmInner<P>>,
}

impl<P: PageDocumentDom + 'static> std::fmt::Debug for IFrameScriptRealm<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IFrameScriptRealm")
            .field("id", &self.inner.id)
            .finish()
    }
}

impl<P: PageDocumentDom + 'static> Clone for IFrameScriptRealm<P> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<P: PageDocumentDom + 'static> IFrameScriptRealm<P> {
    /// Construct over an already-mounted frame. A pre-aborted signal rejects
    /// with the raw abort reason, exactly like `signal.throwIfAborted()`
    /// inside the TypeScript constructor.
    pub fn new(
        frame: P::Frame,
        window: <P::Frame as FrameDom>::Window,
        document: <P::Frame as FrameDom>::Document,
        page_document: P,
        options: ScriptRealmCreateOptions,
    ) -> Result<Self, Cause> {
        options.signal.throw_if_aborted()?;
        let inner = Rc::new(RealmInner {
            id: options.id,
            frame,
            window,
            document,
            page_document,
            signal: options.signal.clone(),
            abort_key: Cell::new(u64::MAX),
            closed: Cell::new(false),
            disposal: RefCell::new(None),
            pending: RefCell::new(HashMap::new()),
            next_pending: Cell::new(0),
        });
        let weak = Rc::downgrade(&inner);
        let key = options.signal.add_abort_listener(Rc::new(move || {
            if let Some(inner) = Weak::upgrade(&weak) {
                let _ = close(&inner);
            }
        }));
        inner.abort_key.set(key);
        Ok(Self { inner })
    }

    /// Identity assigned by the owner of this execution environment.
    pub fn id(&self) -> &ScriptRealmId {
        &self.inner.id
    }

    /// The realm's global object.
    pub fn window(&self) -> &<P::Frame as FrameDom>::Window {
        &self.inner.window
    }

    /// The realm's own document.
    pub fn document(&self) -> &<P::Frame as FrameDom>::Document {
        &self.inner.document
    }

    /// Expose named values without cloning them or replacing different
    /// existing bindings. Incompatible names reject before any installation.
    pub async fn expose(
        &self,
        bindings: BTreeMap<String, ExposedValue>,
    ) -> Result<(), ScriptRealmError> {
        assert_live(&self.inner, Stage::Expose, None)?;
        expose(&self.inner, bindings)
    }

    /// Execute an external classic script in this environment. Loading
    /// failure, execution failure reported for the script's URL, and
    /// environment disposal all reject the operation.
    pub async fn execute(&self, script: ScriptRealmScript) -> Result<(), ScriptRealmError> {
        assert_live(&self.inner, Stage::Execute, Some(&script.url))?;
        let base = self.inner.page_document.base_uri();
        let url = resolve_url(&base, &script.url)
            .map_err(|cause| execution_error(&self.inner, &script.url, Some(cause)))?;
        execute(&self.inner, &url).await
    }

    /// Release environment-owned resources without revoking references
    /// already handed out. Repeated calls share the same outcome, including
    /// a retained disposal failure.
    pub async fn dispose(&self) -> Result<(), Rc<ScriptRealmError>> {
        if let Some(outcome) = self.inner.disposal.borrow().as_ref() {
            return outcome.clone();
        }
        let outcome = close(&self.inner).map_err(|cause| {
            Rc::new(ScriptRealmError::new(
                Stage::Dispose,
                self.inner.id.clone(),
                format!(
                    "script-realms: could not dispose {}",
                    json_string(&self.inner.id.0)
                ),
                None,
                Some(cause),
            ))
        });
        *self.inner.disposal.borrow_mut() = Some(outcome.clone());
        outcome
    }
}

fn expose<P: PageDocumentDom + 'static>(
    inner: &Rc<RealmInner<P>>,
    bindings: BTreeMap<String, ExposedValue>,
) -> Result<(), ScriptRealmError> {
    let wrap = |cause: Cause| {
        ScriptRealmError::new(
            Stage::Expose,
            inner.id.clone(),
            format!(
                "script-realms: could not expose bindings in {}",
                json_string(&inner.id.0)
            ),
            None,
            Some(cause),
        )
    };
    for name in bindings.keys() {
        if RESERVED_BINDINGS.contains(&name.as_str()) || inner.window.has_binding(name) {
            return Err(wrap(Cause::message(format!(
                "binding {} is reserved or already exists",
                json_string(name)
            ))));
        }
    }
    if !inner.window.is_extensible() {
        return Err(wrap(Cause::message(
            "ScriptRealm globals are not extensible",
        )));
    }
    for (name, value) in bindings {
        if let Err(cause) = inner.window.define_exposed_binding(&name, value) {
            return Err(wrap(cause));
        }
    }
    Ok(())
}

/// `throwIfAborted` behind every operation entry, mirroring `assertLive`:
/// closure or an aborted signal rejects with the disposal message and the
/// abort reason as cause.
fn assert_live<P: PageDocumentDom + 'static>(
    inner: &RealmInner<P>,
    stage: Stage,
    url: Option<&str>,
) -> Result<(), ScriptRealmError> {
    if !inner.closed.get() && !inner.signal.aborted() {
        return Ok(());
    }
    Err(ScriptRealmError::new(
        stage,
        inner.id.clone(),
        format!("script-realms: {} is disposed", json_string(&inner.id.0)),
        url.map(str::to_string),
        inner.signal.reason(),
    ))
}

/// The execute-operation error, mirroring `executionError`: message, stage,
/// resolved-or-raw url, and the opaque cause.
fn execution_error<P: PageDocumentDom + 'static>(
    inner: &RealmInner<P>,
    url: &str,
    cause: Option<Cause>,
) -> ScriptRealmError {
    ScriptRealmError::new(
        Stage::Execute,
        inner.id.clone(),
        format!(
            "script-realms: could not execute {} in {}",
            json_string(url),
            json_string(&inner.id.0)
        ),
        Some(url.to_string()),
        cause,
    )
}

/// `close()`: idempotent teardown cancelling every pending execution before
/// detaching the frame. The frame removal failure is the disposal cause.
fn close<P: PageDocumentDom + 'static>(inner: &Rc<RealmInner<P>>) -> Result<(), Cause> {
    if inner.closed.get() {
        return Ok(());
    }
    inner.closed.set(true);
    let key = inner.abort_key.get();
    if key != u64::MAX {
        inner.signal.remove_abort_listener(key);
    }
    let cancels: Vec<Rc<dyn Fn()>> = inner.pending.borrow().values().cloned().collect();
    for cancel in cancels {
        cancel();
    }
    inner.frame.remove()
}

fn execute<P: PageDocumentDom + 'static>(
    inner: &Rc<RealmInner<P>>,
    url: &str,
) -> impl std::future::Future<Output = Result<(), ScriptRealmError>> {
    let inner = Rc::clone(inner);
    let url = url.to_string();
    async move {
        let element = inner.document.create_script_element();
        element.set_async(true);
        element.set_src(&url);
        let (sender, receiver) = oneshot::channel::<Option<ScriptRealmError>>();
        let settled = Rc::new(Cell::new(false));
        let sender = Rc::new(RefCell::new(Some(sender)));

        // Listener removal keys are published by registration and consumed
        // by settlement; u64::MAX means "not yet registered".
        let load_key = Rc::new(Cell::new(u64::MAX));
        let error_key = Rc::new(Cell::new(u64::MAX));
        let window_key = Rc::new(Cell::new(u64::MAX));

        let token = inner.next_pending.get();
        inner.next_pending.set(token + 1);

        // finish(error): idempotent settlement — withdraw the pending cancel,
        // remove all listeners, detach the carrier, then resolve or reject.
        let finish: Rc<dyn Fn(Option<ScriptRealmError>)> = {
            let settled = Rc::clone(&settled);
            let sender = Rc::clone(&sender);
            let inner = Rc::clone(&inner);
            let element = element.clone();
            let window = inner.window.clone();
            let load_key = Rc::clone(&load_key);
            let error_key = Rc::clone(&error_key);
            let window_key = Rc::clone(&window_key);
            Rc::new(move |error| {
                if settled.get() {
                    return;
                }
                settled.set(true);
                inner.pending.borrow_mut().remove(&token);
                let load = load_key.get();
                if load != u64::MAX {
                    element.remove_load_listener(load);
                }
                let element_error = error_key.get();
                if element_error != u64::MAX {
                    element.remove_error_listener(element_error);
                }
                let window_error = window_key.get();
                if window_error != u64::MAX {
                    window.remove_error_listener(window_error);
                }
                element.remove();
                if let Some(sender) = sender.borrow_mut().take() {
                    let _ = sender.send(error);
                }
            })
        };

        // onLoad: successful settlement.
        let load = {
            let finish = Rc::clone(&finish);
            element.add_load_listener(Rc::new(move || finish(None)))
        };
        load_key.set(load);

        // onError: the carrier's error event object is the opaque cause.
        let error = {
            let finish = Rc::clone(&finish);
            let inner = Rc::clone(&inner);
            let url = url.clone();
            element.add_error_listener(Rc::new(move |event| {
                finish(Some(execution_error(&inner, &url, Some(event))));
            }))
        };
        error_key.set(error);

        // onExecutionError: only errors reported for this script's resolved
        // URL settle the operation; the cause prefers the error object over
        // the event message.
        let window_listener = {
            let finish = Rc::clone(&finish);
            let inner = Rc::clone(&inner);
            let url = url.clone();
            let window = inner.window.clone();
            window.add_error_listener(Rc::new(move |event: super::dom::WindowErrorEvent| {
                if event.filename.as_deref() == Some(url.as_str()) {
                    let cause = event.error.unwrap_or_else(|| Cause::message(event.message));
                    finish(Some(execution_error(&inner, &url, Some(cause))));
                }
            }))
        };
        window_key.set(window_listener);

        // cancel: disposal or abort rejects with the signal reason, falling
        // back to the synthetic disposal error.
        let cancel: Rc<dyn Fn()> = {
            let finish = Rc::clone(&finish);
            let inner = Rc::clone(&inner);
            let url = url.clone();
            Rc::new(move || {
                let cause = inner
                    .signal
                    .reason()
                    .unwrap_or_else(|| Cause::message("ScriptRealm disposed"));
                finish(Some(execution_error(&inner, &url, Some(cause))));
            })
        };
        inner.pending.borrow_mut().insert(token, cancel);

        // Insertion happens last; a host refusal settles as a load failure,
        // unless an event already settled the operation during insertion.
        if let Err(cause) = inner.document.append_to_head(&element) {
            finish(Some(execution_error(&inner, &url, Some(cause))));
        }

        match receiver.await {
            Ok(None) => Ok(()),
            Ok(Some(error)) => Err(error),
            Err(_) => Err(execution_error(&inner, &url, None)),
        }
    }
}

/// Page carrier supplying the iframe mount and script URL base, mirroring
/// the `IFrameScriptRealmOptions` interface.
pub struct IFrameScriptRealmOptions<P: PageDocumentDom> {
    pub document: P,
}

/// Factory capturing the provider page without allocating an iframe until
/// requested, mirroring `createIFrameScriptRealmFactory`.
pub struct IFrameScriptRealmFactory<P: PageDocumentDom> {
    page_document: P,
}

/// Capture the provider page without creating an iframe until requested,
/// mirroring `createIFrameScriptRealmFactory({ document })`.
pub fn create_iframe_script_realm_factory<P: PageDocumentDom>(
    options: IFrameScriptRealmOptions<P>,
) -> IFrameScriptRealmFactory<P> {
    IFrameScriptRealmFactory {
        page_document: options.document,
    }
}

impl<P: PageDocumentDom + 'static> IFrameScriptRealmFactory<P> {
    /// Create a ready, named iframe environment. Partial creation cleans up
    /// its frame; the abort reason or host failure is the error cause.
    pub async fn create(
        &self,
        options: ScriptRealmCreateOptions,
    ) -> Result<IFrameScriptRealm<P>, ScriptRealmError>
    where
        P: Clone,
    {
        let id = options.id.clone();
        let wrap = |cause: Cause| {
            ScriptRealmError::new(
                Stage::Create,
                id.clone(),
                format!(
                    "script-realms: could not create iframe {}",
                    json_string(&id.0)
                ),
                None,
                Some(cause),
            )
        };
        // Every step after allocation cleans the partial frame on failure,
        // mirroring the TypeScript `catch` running `frame?.remove()`.
        if let Err(cause) = options.signal.throw_if_aborted() {
            return Err(wrap(cause));
        }
        let frame = self.page_document.create_iframe();
        frame.set_hidden(true);
        frame.set_tab_index(-1);
        frame.set_aria_hidden("true");
        let name = format!("realm-iframe-{}", options.id.0);
        frame.set_name(&name);
        frame.set_title(&name);
        frame.set_data_realm(&options.id.0);
        let fail = |cause: Cause| {
            let _ = frame.remove();
            wrap(cause)
        };
        if let Err(cause) = self.page_document.append_to_body(&frame) {
            return Err(fail(cause));
        }
        let unavailable = || Cause::message("initial iframe document is unavailable");
        let window = match frame.content_window() {
            Some(window) => window,
            None => return Err(fail(unavailable())),
        };
        let document = match frame.content_document() {
            Some(document) => document,
            None => return Err(fail(unavailable())),
        };
        document.set_title(&name);
        if let Err(cause) = options.signal.throw_if_aborted() {
            return Err(fail(cause));
        }
        match IFrameScriptRealm::new(
            frame.clone(),
            window,
            document,
            self.page_document.clone(),
            options,
        ) {
            Ok(realm) => Ok(realm),
            Err(cause) => Err(fail(cause)),
        }
    }
}
