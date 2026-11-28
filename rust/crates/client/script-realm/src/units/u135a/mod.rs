//! Disposable provider registry for admitted legacy plugin realms.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealmId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Create,
    Expose,
    Execute,
    Dispose,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Error {
    pub realm: RealmId,
    pub stage: Stage,
    pub script: Option<String>,
    pub message: String,
}

pub type Operation<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + 'a>>;

pub trait LegacyRealm {
    type Value;
    type AdmittedScript;

    fn id(&self) -> &RealmId;
    fn expose(&mut self, bindings: BTreeMap<String, Self::Value>) -> Operation<'_, ()>;
    fn execute(&mut self, script: Self::AdmittedScript) -> Operation<'_, ()>;
    fn dispose(&mut self) -> Operation<'_, ()>;
}

pub trait Factory<R> {
    fn create<'a>(&'a self, id: RealmId, cancelled: impl Fn() -> bool + 'a) -> Operation<'a, R>;
}

type Providers<F> = Rc<RefCell<BTreeMap<String, Rc<F>>>>;

pub struct Registry<F>(Providers<F>);

impl<F> Default for Registry<F> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(BTreeMap::new())))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateProvider(pub String);

pub struct Registration<F> {
    providers: Weak<RefCell<BTreeMap<String, Rc<F>>>>,
    name: String,
}

impl<F> Drop for Registration<F> {
    fn drop(&mut self) {
        if let Some(providers) = self.providers.upgrade() {
            let removed = providers.borrow_mut().remove(&self.name);
            drop(removed);
        }
    }
}

impl<F> Registry<F> {
    pub fn register(&self, name: String, factory: F) -> Result<Registration<F>, DuplicateProvider> {
        let mut providers = self.0.borrow_mut();
        if providers.contains_key(&name) {
            return Err(DuplicateProvider(name));
        }
        providers.insert(name.clone(), Rc::new(factory));
        Ok(Registration {
            providers: Rc::downgrade(&self.0),
            name,
        })
    }

    pub fn factory(&self, name: &str, id: &RealmId) -> Result<Rc<F>, Error> {
        self.0.borrow().get(name).cloned().ok_or_else(|| Error {
            realm: id.clone(),
            stage: Stage::Create,
            script: None,
            message: format!("script-realms: provider {name:?} is not registered"),
        })
    }

    pub async fn create<R>(
        &self,
        name: &str,
        id: RealmId,
        cancelled: impl Fn() -> bool,
    ) -> Result<R, Error>
    where
        F: Factory<R>,
        R: LegacyRealm,
    {
        let factory = self.factory(name, &id)?;
        if cancelled() {
            return Err(Error {
                realm: id,
                stage: Stage::Create,
                script: None,
                message: "script-realms: creation cancelled".into(),
            });
        }
        factory.create(id, cancelled).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposal_withdraws_only_future_creations() {
        let registry = Registry::default();
        let id = RealmId("legacy".into());
        assert_eq!(
            registry.factory("provider", &id).unwrap_err().stage,
            Stage::Create
        );
        let registration = registry.register("provider".into(), 7u8).unwrap();
        let active = registry.factory("provider", &id).unwrap();
        assert!(matches!(
            registry.register("provider".into(), 6),
            Err(DuplicateProvider(_))
        ));
        drop(registration);
        assert!(registry.factory("provider", &id).is_err());
        let _replacement = registry.register("provider".into(), 8).unwrap();
        assert_eq!(*registry.factory("provider", &id).unwrap(), 8);
        assert_eq!(*active, 7);
    }
}
