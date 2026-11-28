//! Browser/native-shell composition of the connector-account surfaces.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use super::locales;
use super::presentation::{AccountCommandPort, AccountCommandState, CommandRunOutcome};
use super::registry::ConnectorAccountError;
use super::state::{BrowserAccounts, ConnectorAccountsState};
use super::types::{
    ConnectorAccountCommand, ConnectorAccountEntry, ConnectorOperationId, LocalizedText,
};

/// The service dependency names of the TypeScript browser plugin.
pub const INJECT: [&str; 4] = ["remote", "remote.connectorAccounts", "slots", "locale"];

pub type TextResolver = Arc<dyn Fn(&LocalizedText) -> String + Send + Sync>;
pub type AuthorizationOpener = Rc<dyn Fn(String)>;

/// Shared browser/native-shell account controller. It owns the local follow state and invokes the
/// native authorization opener only after the URL policy has accepted the exact page string.
#[derive(Clone)]
pub struct ConnectorAccountController {
    browser: Rc<RefCell<BrowserAccounts>>,
    port: Arc<dyn AccountCommandPort>,
    open_authorization: AuthorizationOpener,
}

impl ConnectorAccountController {
    pub fn new(port: Arc<dyn AccountCommandPort>, open_authorization: AuthorizationOpener) -> Self {
        Self {
            browser: Rc::new(RefCell::new(BrowserAccounts::new())),
            port,
            open_authorization,
        }
    }

    pub fn state(&self) -> ConnectorAccountsState {
        self.browser.borrow().state().clone()
    }

    pub fn browser(&self) -> Rc<RefCell<BrowserAccounts>> {
        Rc::clone(&self.browser)
    }

    /// Publish one Host view without opening its pages yet. The runtime uses this split to preserve
    /// the source ordering: store subscribers synchronize bundle surfaces before `track` opens pages.
    pub fn publish(&self, entries: Vec<ConnectorAccountEntry>) -> Vec<String> {
        self.browser.borrow_mut().show(entries)
    }

    pub fn open_pages(&self, pages: Vec<String>) {
        for page in pages {
            (self.open_authorization)(page);
        }
    }

    /// Publish one Host view and open every newly seen authorization page once.
    pub fn show(&self, entries: Vec<ConnectorAccountEntry>) {
        let pages = self.publish(entries);
        self.open_pages(pages);
    }

    pub fn follow(&self, key: &str, id: ConnectorOperationId) {
        let page = self.browser.borrow_mut().follow(key, id);
        if let Some(page) = page {
            (self.open_authorization)(page);
        }
    }

    pub fn failed(&self) {
        self.browser.borrow_mut().failed();
    }

    pub fn dismiss_notice(&self) {
        self.browser.borrow_mut().dismiss_notice();
    }

    pub fn carrier_failed(&self) {
        self.browser.borrow_mut().carrier_failed();
    }

    pub fn stream_failed(&self) {
        self.browser.borrow_mut().stream_failed();
    }

    pub fn dispose(&self) {
        self.browser.borrow_mut().dispose();
    }

    /// Execute one surface command with exact pending, follow, open, and failure semantics.
    /// The mutable pending cell is intentionally outside the browser state: each mounted surface
    /// has its own independent pending call in the source React hook.
    pub async fn run_command(
        &self,
        pending: &Rc<RefCell<AccountCommandState>>,
        entry: &ConnectorAccountEntry,
        command: &ConnectorAccountCommand,
    ) -> CommandRunOutcome {
        match command {
            ConnectorAccountCommand::Start { operation } => {
                if !pending.borrow_mut().begin() {
                    return CommandRunOutcome::Busy;
                }
                let answer = self.port.start(entry.key.clone(), operation.clone()).await;
                pending.borrow_mut().finish();
                match answer {
                    Ok(id) => {
                        self.follow(&entry.key, id.clone());
                        CommandRunOutcome::Started(id)
                    }
                    Err(_) => {
                        self.failed();
                        CommandRunOutcome::Failed
                    }
                }
            }
            ConnectorAccountCommand::Cancel => {
                let Some(operation) = entry.operation.clone() else {
                    return CommandRunOutcome::NoOperation;
                };
                if !pending.borrow_mut().begin() {
                    return CommandRunOutcome::Busy;
                }
                let answer = self.port.cancel(entry.key.clone(), operation.id).await;
                pending.borrow_mut().finish();
                match answer {
                    Ok(()) => CommandRunOutcome::Cancelled,
                    Err(_) => {
                        self.failed();
                        CommandRunOutcome::Failed
                    }
                }
            }
            ConnectorAccountCommand::Open => {
                let page = entry
                    .operation
                    .as_ref()
                    .and_then(|operation| operation.authorization_url.as_ref())
                    .filter(|url| super::state::authorization_page_allowed(url))
                    .cloned();
                if let Some(page) = page {
                    (self.open_authorization)(page.clone());
                    CommandRunOutcome::OpenAuthorization(page)
                } else {
                    CommandRunOutcome::NoOperation
                }
            }
        }
    }
}

/// One envelope yielded by the connector-account Remote stream. `accept` acknowledges the item
/// after its complete account set has been published locally, matching the gateway stream contract.
pub struct ConnectorAccountStreamItem {
    pub view: super::types::ConnectorAccountsView,
    pub accept: Box<dyn FnOnce() + Send>,
}

/// Transport events of the single Host observation stream.
pub enum ConnectorAccountStreamEvent {
    Item(ConnectorAccountStreamItem),
    /// Recoverable carrier loss; the next item marks the state linked again.
    CarrierFailed,
    /// Terminal stream failure. The Host keeps the detailed diagnostic; the surface disables actions.
    Failed(ConnectorAccountError),
}

/// Consume one Host stream into the shared browser state. Natural end simply ends this pump; the
/// transport adapter decides whether an unexpected end must first emit [`ConnectorAccountStreamEvent::Failed`].
/// Items yielded after controller disposal are dropped without publication or acknowledgement, exactly
/// like the TypeScript disposal race guard.
pub async fn observe_connector_accounts_stream<S>(
    controller: ConnectorAccountController,
    mut stream: S,
) where
    S: dsh_prelude::futures::Stream<Item = ConnectorAccountStreamEvent> + Unpin,
{
    use dsh_prelude::futures::StreamExt;
    while let Some(event) = stream.next().await {
        if controller.browser.borrow().is_disposed() {
            return;
        }
        match event {
            ConnectorAccountStreamEvent::Item(item) => {
                if controller.browser.borrow().is_disposed() {
                    return;
                }
                controller.show(item.view.accounts);
                (item.accept)();
            }
            ConnectorAccountStreamEvent::CarrierFailed => controller.carrier_failed(),
            ConnectorAccountStreamEvent::Failed(_) => {
                controller.stream_failed();
                return;
            }
        }
    }
}

/// The face every surface entry injects.
#[derive(Clone)]
pub struct ConnectorAccountFace {
    pub controller: ConnectorAccountController,
    pub resolve_text: TextResolver,
}

impl ConnectorAccountFace {
    pub fn start(
        &self,
        key: String,
        operation: String,
    ) -> dsh_prelude::futures::future::BoxFuture<
        'static,
        Result<ConnectorOperationId, ConnectorAccountError>,
    > {
        self.controller.port.start(key, operation)
    }

    pub fn cancel(
        &self,
        key: String,
        id: ConnectorOperationId,
    ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), ConnectorAccountError>> {
        self.controller.port.cancel(key, id)
    }

    pub fn resolve_text(&self, text: &LocalizedText) -> String {
        (self.resolve_text)(text)
    }

    pub fn follow(&self, key: &str, id: ConnectorOperationId) {
        self.controller.follow(key, id);
    }

    pub fn failed(&self) {
        self.controller.failed();
    }

    pub fn dismiss_notice(&self) {
        self.controller.dismiss_notice();
    }

    pub fn connector_accounts_state(&self) -> ConnectorAccountsState {
        self.controller.state()
    }
}

/// The face of a bundle's own surfaces, which show the bundle's account.
#[derive(Clone)]
pub struct ConnectorBundleAccountFace {
    pub face: ConnectorAccountFace,
    pub account: String,
}

/// Native composition port used by the GPUI slot integration. Each registration returns a
/// withdrawer; withdrawers are idempotent at this boundary and dropping without a call is a leak
/// just like failing to invoke the TypeScript disposer.
pub trait ConnectorSurfaceRegistry {
    fn register_dictionaries(
        &mut self,
        namespace: &'static str,
        lookup: fn(dsh_ui_prelude::Locale, &str) -> Option<&'static str>,
    ) -> Box<dyn FnOnce()>;
    fn register_page_surfaces(&mut self, face: ConnectorAccountFace) -> Box<dyn FnOnce()>;
    fn register_bundle_surfaces(
        &mut self,
        package_name: &str,
        account: &str,
        face: ConnectorBundleAccountFace,
    ) -> Box<dyn FnOnce()>;
}

struct ShownBundle {
    package_name: String,
    account: String,
    withdraw: Box<dyn FnOnce()>,
}

/// Applies the browser plugin lifecycle: dictionaries and page surfaces once, one stream-owned
/// account state, and dynamically mounted bundle sections/prompts keyed by package.
pub struct ConnectorClientRuntime<R: ConnectorSurfaceRegistry> {
    face: ConnectorAccountFace,
    registry: R,
    shown: Vec<ShownBundle>,
    lifetime: Vec<Box<dyn FnOnce()>>,
    mounted: bool,
}

impl<R: ConnectorSurfaceRegistry> ConnectorClientRuntime<R> {
    pub fn new(face: ConnectorAccountFace, registry: R) -> Self {
        Self {
            face,
            registry,
            shown: Vec::new(),
            lifetime: Vec::new(),
            mounted: false,
        }
    }

    pub fn face(&self) -> &ConnectorAccountFace {
        &self.face
    }

    /// Mount plugin-lifetime surfaces and dictionaries. Calling this twice is a no-op.
    pub fn mount(&mut self) {
        if self.mounted {
            return;
        }
        self.mounted = true;
        self.lifetime.push(
            self.registry
                .register_dictionaries(locales::NS, locales::lookup),
        );
        self.lifetime
            .push(self.registry.register_page_surfaces(self.face.clone()));
        self.sync_bundle_surfaces();
    }

    /// Publish a Host account view, then synchronize bundle surfaces in the same state transition.
    pub fn show(&mut self, entries: Vec<ConnectorAccountEntry>) {
        let pages = self.face.controller.publish(entries);
        self.sync_bundle_surfaces();
        self.face.controller.open_pages(pages);
    }

    /// Synchronize `plugins.bundle.config` and `plugins.bundle.activation` ownership exactly:
    /// withdraw a package whose owning account disappears or changes key, and mount newly owned
    /// packages in Host publication order.
    pub fn sync_bundle_surfaces(&mut self) {
        if !self.mounted {
            return;
        }
        let state = self.face.controller.state();
        let mut owned: Vec<(String, String)> = Vec::new();
        for entry in state.accounts {
            if let Some(package_name) = entry.package_name {
                if !owned.iter().any(|(package, _)| package == &package_name) {
                    owned.push((package_name, entry.key));
                }
            }
        }

        let mut index = 0;
        while index < self.shown.len() {
            let current = owned.iter().find_map(|(package, account)| {
                (package == &self.shown[index].package_name).then_some(account.as_str())
            });
            if current == Some(self.shown[index].account.as_str()) {
                index += 1;
                continue;
            }
            let shown = self.shown.remove(index);
            (shown.withdraw)();
        }

        for (package_name, account) in owned {
            if self
                .shown
                .iter()
                .any(|shown| shown.package_name == package_name)
            {
                continue;
            }
            let bundle_face = ConnectorBundleAccountFace {
                face: self.face.clone(),
                account: account.clone(),
            };
            let withdraw =
                self.registry
                    .register_bundle_surfaces(&package_name, &account, bundle_face);
            self.shown.push(ShownBundle {
                package_name,
                account,
                withdraw,
            });
        }
    }

    pub fn shown_bundles(&self) -> Vec<(String, String)> {
        self.shown
            .iter()
            .map(|shown| (shown.package_name.clone(), shown.account.clone()))
            .collect()
    }

    /// Unload every surface, dictionary, and the account stream state.
    pub fn dispose(&mut self) {
        for shown in self.shown.drain(..) {
            (shown.withdraw)();
        }
        for withdraw in self.lifetime.drain(..) {
            withdraw();
        }
        self.face.controller.dispose();
        self.mounted = false;
    }
}

impl<R: ConnectorSurfaceRegistry> Drop for ConnectorClientRuntime<R> {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Construct and mount the plugin using explicitly injected native ports. This is the Rust
/// equivalent of `apply(ctx)`; Cordis/slot discovery is supplied by `registry` at the integration seam.
pub fn apply<R: ConnectorSurfaceRegistry>(
    registry: R,
    port: Arc<dyn AccountCommandPort>,
    open_authorization: AuthorizationOpener,
    resolve_text: TextResolver,
) -> ConnectorClientRuntime<R> {
    let controller = ConnectorAccountController::new(port, open_authorization);
    let face = ConnectorAccountFace {
        controller,
        resolve_text,
    };
    let mut runtime = ConnectorClientRuntime::new(face, registry);
    runtime.mount();
    runtime
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use dsh_prelude::futures::executor::block_on;

    use super::*;
    use crate::units::u139c::types::{
        ConnectorAccountActivationCopy, ConnectorAccountCopy, ConnectorAccountDisplay,
        ConnectorAccountOperationRef, ConnectorAccountPhase,
    };

    struct NoopPort;
    impl AccountCommandPort for NoopPort {
        fn start(
            &self,
            _key: String,
            _operation: String,
        ) -> dsh_prelude::futures::future::BoxFuture<
            'static,
            Result<ConnectorOperationId, ConnectorAccountError>,
        > {
            Box::pin(async { Ok("op".into()) })
        }
        fn cancel(
            &self,
            _key: String,
            _id: ConnectorOperationId,
        ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), ConnectorAccountError>>
        {
            Box::pin(async { Ok(()) })
        }
    }

    #[derive(Default)]
    struct Slots {
        log: Mutex<Vec<String>>,
        bundles: Mutex<Vec<(String, String, u64)>>,
        next: Mutex<u64>,
    }

    impl ConnectorSurfaceRegistry for Arc<Slots> {
        fn register_dictionaries(
            &mut self,
            namespace: &'static str,
            _lookup: fn(dsh_ui_prelude::Locale, &str) -> Option<&'static str>,
        ) -> Box<dyn FnOnce()> {
            self.log.lock().unwrap().push(format!("locale+{namespace}"));
            let log = Arc::clone(self);
            Box::new(move || log.log.lock().unwrap().push(format!("locale-{namespace}")))
        }

        fn register_page_surfaces(&mut self, _face: ConnectorAccountFace) -> Box<dyn FnOnce()> {
            self.log.lock().unwrap().push("page+".into());
            let log = Arc::clone(self);
            Box::new(move || log.log.lock().unwrap().push("page-".into()))
        }

        fn register_bundle_surfaces(
            &mut self,
            package_name: &str,
            account: &str,
            _face: ConnectorBundleAccountFace,
        ) -> Box<dyn FnOnce()> {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            let id = *next;
            self.bundles
                .lock()
                .unwrap()
                .push((package_name.into(), account.into(), id));
            let slots = Arc::clone(self);
            Box::new(move || {
                slots
                    .bundles
                    .lock()
                    .unwrap()
                    .retain(|(_, _, existing)| *existing != id);
            })
        }
    }

    fn entry(key: &str, package_name: Option<&str>) -> ConnectorAccountEntry {
        ConnectorAccountEntry {
            key: key.into(),
            package_name: package_name.map(str::to_owned),
            copy: ConnectorAccountCopy {
                title: "Fixture account".into(),
                hint: "Shared.".into(),
                activation: ConnectorAccountActivationCopy {
                    title: "Connect".into(),
                    body: "On.".into(),
                    connect: "Connect".into(),
                },
            },
            display: ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Disconnected,
                status: "Not connected".into(),
                badge: None,
                buttons: Vec::new(),
                connect: None,
                detail: None,
                notes: Vec::new(),
                failure: None,
            },
            operation: None,
            result: None,
        }
    }

    fn runtime(slots: Arc<Slots>) -> ConnectorClientRuntime<Arc<Slots>> {
        apply(
            slots,
            Arc::new(NoopPort),
            Rc::new(|_| {}),
            Arc::new(|text| text.resolve(dsh_ui_prelude::Locale::En).to_owned()),
        )
    }

    #[test]
    fn mounts_page_surfaces_once_and_synchronizes_bundle_ownership() {
        let slots = Arc::new(Slots::default());
        let mut runtime = runtime(slots.clone());
        assert_eq!(
            slots.log.lock().unwrap().as_slice(),
            ["locale+connectorAccount", "page+"]
        );
        assert!(runtime.shown_bundles().is_empty());

        runtime.show(vec![
            entry("@acme/fixture", Some("@acme/fixture")),
            entry("@acme/other", Some("@acme/other")),
            entry("mcp:custom", None),
        ]);
        assert_eq!(
            runtime.shown_bundles(),
            [
                ("@acme/fixture".into(), "@acme/fixture".into()),
                ("@acme/other".into(), "@acme/other".into()),
            ]
        );

        runtime.show(vec![entry("mcp:other", Some("@acme/other"))]);
        assert_eq!(
            runtime.shown_bundles(),
            [("@acme/other".into(), "mcp:other".into())]
        );
        assert_eq!(
            slots
                .bundles
                .lock()
                .unwrap()
                .iter()
                .map(|(package, account, _)| (package.clone(), account.clone()))
                .collect::<Vec<_>>(),
            [("@acme/other".into(), "mcp:other".into())]
        );

        runtime.dispose();
        assert!(runtime.shown_bundles().is_empty());
        assert!(slots.bundles.lock().unwrap().is_empty());
        assert_eq!(
            slots.log.lock().unwrap().as_slice(),
            [
                "locale+connectorAccount",
                "page+",
                "locale-connectorAccount",
                "page-"
            ]
        );
    }

    #[test]
    fn open_command_uses_validated_current_authorization_page() {
        let slots = Arc::new(Slots::default());
        let runtime = runtime(slots);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let controller = ConnectorAccountController::new(
            Arc::new(NoopPort),
            Rc::new({
                let opened = opened.clone();
                move |url| opened.borrow_mut().push(url)
            }),
        );
        drop(runtime);
        let mut item = entry("fixture", None);
        item.operation = Some(ConnectorAccountOperationRef {
            id: "op".into(),
            authorization_url: Some("https://example.com/a".into()),
        });
        let pending = Rc::new(RefCell::new(AccountCommandState::default()));
        assert_eq!(
            block_on(controller.run_command(&pending, &item, &ConnectorAccountCommand::Open,)),
            CommandRunOutcome::OpenAuthorization("https://example.com/a".into())
        );
        assert_eq!(opened.borrow().as_slice(), ["https://example.com/a"]);
    }
}
