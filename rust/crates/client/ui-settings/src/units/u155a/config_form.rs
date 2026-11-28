use super::{
    DEVELOPER_TOOLS_NAMESPACE, DeveloperToolsPreference, Listener, RemoteFailure,
    SettingsDescribeFace, SettingsDescribeMirror, SettingsNamespaceView, SettingsPathOp,
    SettingsRemote, Spawn, Subscription, observable::SnapshotStore, schema::SettingsSchemaService,
};
use dsh_prelude::{
    futures::{
        FutureExt,
        future::{LocalBoxFuture, Shared, ready},
    },
    serde_json::Value,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigFormStatus {
    Loading,
    Ready,
    Unavailable,
}

/// Stable view of one accepted section and its write-fencing metadata.
#[derive(Clone, Debug)]
pub struct ConfigFormSnapshot {
    pub status: ConfigFormStatus,
    pub value: Option<Rc<Value>>,
    pub base: Option<Rc<Value>>,
    pub user: Option<Rc<Value>>,
    pub revision: Option<u64>,
    pub writable: bool,
}

type Write = Shared<LocalBoxFuture<'static, Result<bool, RemoteFailure>>>;
type Decoder = Rc<dyn Fn(&Value) -> Option<Value>>;

struct Controller {
    namespace: String,
    decoder: Option<Decoder>,
    schema: Rc<SettingsSchemaService>,
    mirror: SettingsDescribeMirror,
    remote: Rc<dyn SettingsRemote>,
    spawn: Spawn,
    store: SnapshotStore<ConfigFormSnapshot>,
    previous_row: RefCell<Option<Rc<SettingsNamespaceView>>>,
    tail: RefCell<Option<Write>>,
    write_generation: Cell<u64>,
    pending_revision: Cell<Option<u64>>,
    disposed: Cell<bool>,
    watch: RefCell<Option<Subscription>>,
}

/// A per-namespace accepted settings value and serialized Host mutation queue.
#[derive(Clone)]
pub struct ConfigForm(Rc<Controller>);

impl ConfigForm {
    /// Create a scope, optionally supplying a domain decoder instead of the wire schema.
    pub fn new(
        namespace: impl Into<String>,
        decoder: Option<Decoder>,
        mirror: SettingsDescribeMirror,
        schema: Rc<SettingsSchemaService>,
        remote: Rc<dyn SettingsRemote>,
        spawn: Spawn,
    ) -> Self {
        let inner = Rc::new(Controller {
            namespace: namespace.into(),
            decoder,
            schema,
            mirror,
            remote,
            spawn,
            store: SnapshotStore::new(ConfigFormSnapshot {
                status: ConfigFormStatus::Loading,
                value: None,
                base: None,
                user: None,
                revision: None,
                writable: false,
            }),
            previous_row: RefCell::new(None),
            tail: RefCell::new(None),
            write_generation: Cell::new(0),
            pending_revision: Cell::new(None),
            disposed: Cell::new(false),
            watch: RefCell::new(None),
        });
        let weak = Rc::downgrade(&inner);
        let subscription = inner.mirror.subscribe(Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.derive();
            }
        }));
        inner.watch.replace(Some(subscription));
        inner.derive();
        Self(inner)
    }

    pub fn get_snapshot(&self) -> Rc<ConfigFormSnapshot> {
        self.0.store.read()
    }
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        self.0.store.subscribe(listener)
    }

    /// Write one field atomically.
    pub fn set(
        &self,
        field: impl Into<String>,
        value: Value,
    ) -> LocalBoxFuture<'static, Result<bool, RemoteFailure>> {
        self.mutate(
            vec![SettingsPathOp::Set {
                path: vec![field.into()],
                value,
            }],
            None,
        )
    }

    /// Clear an override without writing through a composition default.
    pub fn unset(
        &self,
        field: impl Into<String>,
    ) -> LocalBoxFuture<'static, Result<bool, RemoteFailure>> {
        self.mutate(
            vec![SettingsPathOp::Unset {
                path: vec![field.into()],
            }],
            None,
        )
    }

    /// Queue an owned batch with an optional editor-pinned revision. Refusal
    /// is `Ok(false)`; a failed transport remains an error and does not block the queue.
    pub fn mutate(
        &self,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
    ) -> LocalBoxFuture<'static, Result<bool, RemoteFailure>> {
        let inner = self.0.clone();
        if inner.disposed.get() {
            return ready(Ok(false)).boxed_local();
        }
        let generation = inner.advance_generation();
        let previous = inner.tail.borrow().clone();
        let write = async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let outcome = if inner.disposed.get() {
                Ok(false)
            } else {
                inner.write(ops, expected_revision, generation).await
            };
            if generation == inner.write_generation.get() {
                inner.tail.replace(None);
            }
            outcome
        }
        .boxed_local()
        .shared();
        self.0.tail.replace(Some(write.clone()));
        let running = write.clone();
        (self.0.spawn)(
            async move {
                let _ = running.await;
            }
            .boxed_local(),
        );
        write.boxed_local()
    }

    /// Stop deriving and accepting writes immediately, then drain the wire operation.
    pub fn dispose(&self) -> LocalBoxFuture<'static, ()> {
        self.0.disposed.set(true);
        self.0.watch.replace(None);
        let tail = self.0.tail.borrow().clone();
        async move {
            if let Some(write) = tail {
                let _ = write.await;
            }
        }
        .boxed_local()
    }
}

impl Controller {
    fn advance_generation(&self) -> u64 {
        let generation = self.write_generation.get() + 1;
        self.write_generation.set(generation);
        generation
    }

    fn latest(&self, generation: u64) -> bool {
        !self.disposed.get() && generation == self.write_generation.get()
    }

    async fn write(
        &self,
        ops: Vec<SettingsPathOp>,
        expected_revision: Option<u64>,
        generation: u64,
    ) -> Result<bool, RemoteFailure> {
        let revision = expected_revision
            .or(self.pending_revision.get())
            .or(self.store.read().revision);
        match self
            .remote
            .mutate(self.namespace.clone(), ops, revision)
            .await
        {
            Err(RemoteFailure::Refused(_)) => {
                if self.latest(generation) {
                    self.pending_revision.set(None);
                    self.mirror.load().await;
                }
                Ok(false)
            }
            Err(failure) => Err(failure),
            Ok(view) => {
                if self.latest(generation) {
                    self.pending_revision.set(None);
                    self.mirror.accept_view(view);
                } else if !self.disposed.get() {
                    self.pending_revision.set(Some(view.revision));
                }
                Ok(true)
            }
        }
    }

    fn derive(&self) {
        if self.disposed.get() {
            return;
        }
        let mirrored = self.mirror.get_snapshot();
        let Some(document) = &mirrored.view else {
            return;
        };
        let row = document
            .namespaces
            .iter()
            .find(|row| row.ns == self.namespace);
        let previous = self.previous_row.borrow().clone();
        let before = self.store.read();
        let mut next = (*before).clone();
        next.writable = document.writable;
        let changed_row = match (row, &previous) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        match row {
            None => next.status = ConfigFormStatus::Unavailable,
            Some(row) if changed_row => {
                let decoded = match &self.decoder {
                    Some(decode) => decode(&row.value),
                    None if row.value.is_object() => self
                        .schema
                        .rehydrate(&row.schema)
                        .ok()
                        .and_then(|schema| self.schema.validate(&schema, &row.value).ok())
                        .map(|()| row.value.clone()),
                    None => None,
                };
                if self.disposed.get() {
                    return;
                }
                if let Some(value) = decoded {
                    next.status = ConfigFormStatus::Ready;
                    next.value = Some(Rc::new(value));
                }
                next.revision = Some(row.revision);
                next.base = row.base.clone().map(Rc::new);
                next.user = row.user.clone().map(Rc::new);
            }
            Some(_) => {}
        }
        self.previous_row.replace(row.cloned());
        if before.status != next.status
            || before.writable != next.writable
            || before.revision != next.revision
            || !same_value(&before.value, &next.value)
            || !same_value(&before.base, &next.base)
            || !same_value(&before.user, &next.user)
        {
            self.store.publish(next);
        }
    }
}

fn same_value(a: &Option<Rc<Value>>, b: &Option<Rc<Value>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b) || ((!a.is_array() && !a.is_object()) && a == b),
        (None, None) => true,
        _ => false,
    }
}

/// Settings-scoped owner which shares one writer per namespace.
pub struct ConfigForms {
    forms: RefCell<HashMap<String, ConfigForm>>,
    disposed: Cell<bool>,
    mirror: SettingsDescribeMirror,
    schema: Rc<SettingsSchemaService>,
    remote: Rc<dyn SettingsRemote>,
    spawn: Spawn,
    pub developer_tools: DeveloperToolsPreference,
}

impl ConfigForms {
    pub fn new(
        mirror: SettingsDescribeMirror,
        schema: Rc<SettingsSchemaService>,
        remote: Rc<dyn SettingsRemote>,
        spawn: Spawn,
    ) -> Self {
        let form = ConfigForm::new(
            DEVELOPER_TOOLS_NAMESPACE,
            None,
            mirror.clone(),
            schema.clone(),
            remote.clone(),
            spawn.clone(),
        );
        let forms = Self {
            forms: RefCell::new(HashMap::from([(
                DEVELOPER_TOOLS_NAMESPACE.into(),
                form.clone(),
            )])),
            disposed: Cell::new(false),
            mirror,
            schema,
            remote,
            spawn,
            developer_tools: DeveloperToolsPreference::new(form),
        };
        drop(forms.mirror.ensure());
        forms
    }

    pub fn describe(&self) -> SettingsDescribeFace {
        self.mirror.face()
    }

    /// Get (or create) the accepted values and write queue for one Host entry.
    pub fn get(&self, namespace: &str) -> ConfigForm {
        if let Some(form) = self.forms.borrow().get(namespace) {
            return form.clone();
        }
        let form = ConfigForm::new(
            namespace,
            None,
            self.mirror.clone(),
            self.schema.clone(),
            self.remote.clone(),
            self.spawn.clone(),
        );
        if self.disposed.get() {
            drop(form.dispose());
        } else {
            self.forms
                .borrow_mut()
                .insert(namespace.into(), form.clone());
            drop(self.mirror.ensure());
        }
        form
    }

    /// Own a feature registration while any watched namespace is served. The
    /// callback receives the entire served membership in Host order on entry.
    pub fn while_served(
        &self,
        namespaces: Vec<String>,
        register: impl Fn(&[String]) -> Subscription + 'static,
    ) -> Subscription {
        let mirror = self.mirror.face();
        let registration = Rc::new(RefCell::new(None));
        let registering = Rc::new(Cell::new(false));
        let sync = {
            let registration = registration.clone();
            Rc::new(move || {
                if registering.get() {
                    return;
                }
                let served = || {
                    mirror
                        .get_snapshot()
                        .view
                        .as_ref()
                        .map(|doc| {
                            doc.namespaces
                                .iter()
                                .map(|row| row.ns.clone())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                };
                let is_watched =
                    |served: &[String]| namespaces.iter().any(|ns| served.contains(ns));
                let names = served();
                if is_watched(&names) {
                    if registration.borrow().is_none() {
                        registering.set(true);
                        struct Clear<'a>(&'a Cell<bool>);
                        impl Drop for Clear<'_> {
                            fn drop(&mut self) {
                                self.0.set(false);
                            }
                        }
                        let _clear = Clear(&registering);
                        let off = register(&names);
                        if is_watched(&served()) {
                            registration.replace(Some(off));
                        }
                    }
                } else {
                    drop(registration.replace(None));
                }
            })
        };
        let watch = self.mirror.subscribe(sync.clone());
        drop(self.mirror.ensure());
        sync();
        Subscription::new(move || {
            drop(watch);
            drop(registration.replace(None));
        })
    }

    /// Retire every form and settle after their active writes drain.
    pub fn dispose(&self) -> LocalBoxFuture<'static, ()> {
        self.disposed.set(true);
        let forms: Vec<_> = self
            .forms
            .borrow_mut()
            .drain()
            .map(|(_, form)| form.dispose())
            .collect();
        async move {
            dsh_prelude::futures::future::join_all(forms).await;
        }
        .boxed_local()
    }
}

impl Drop for ConfigForms {
    fn drop(&mut self) {
        drop(self.dispose());
    }
}
