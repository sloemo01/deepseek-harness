use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::observable::Observable;

/// Resolver for a keyed standard source. Returning `None` means the member is
/// absent for that key; it is intentionally distinct from a present empty value.
pub type KeyedStandardSource = Rc<dyn Fn(&str, Option<&str>) -> Option<Rc<dyn Any>>>;

/// Controller-owned binding facade narrowed to what session standard sources use.
#[derive(Clone)]
pub struct SessionBinding {
    pub session_id: String,
    /// Opaque controller/session context token. Adapters can downcast it to
    /// their lane-owned binding without this crate knowing that type.
    pub context: Rc<dyn Any>,
}

/// Materialized renderer binding. The maps are complete for the declared
/// roster; absent-session bindings contain the same keys with `None`/empty
/// values so hook call order never depends on selection.
#[derive(Clone)]
pub struct StandardSourceBinding {
    pub key: Option<String>,
    pub context: Option<Rc<dyn Any>>,
    pub hooks: HashMap<String, Option<Rc<dyn Observable<Rc<dyn Any>>>>>,
    pub keyed_hooks: HashMap<String, Option<KeyedStandardSource>>,
    pub props: HashMap<String, Option<Rc<dyn Any>>>,
}

/// Bare values produced by one session-scoped contribution.
#[derive(Clone, Default)]
pub struct SessionSourceContribution {
    pub hooks: HashMap<String, Rc<dyn Observable<Rc<dyn Any>>>>,
    pub keyed_hooks: HashMap<String, KeyedStandardSource>,
    pub props: HashMap<String, Rc<dyn Any>>,
}

type Resolver = Rc<dyn Fn(&SessionBinding) -> SessionSourceContribution>;

/// Static roster and per-session resolver for one contribution.
#[derive(Clone)]
pub struct SessionSourceDescriptor {
    pub hooks: Vec<String>,
    pub keyed_hooks: Vec<String>,
    pub props: Vec<String>,
    pub resolve: Resolver,
}

impl SessionSourceDescriptor {
    pub fn new(
        hooks: impl IntoIterator<Item = impl Into<String>>,
        keyed_hooks: impl IntoIterator<Item = impl Into<String>>,
        props: impl IntoIterator<Item = impl Into<String>>,
        resolve: impl Fn(&SessionBinding) -> SessionSourceContribution + 'static,
    ) -> Self {
        Self {
            hooks: hooks.into_iter().map(Into::into).collect(),
            keyed_hooks: keyed_hooks.into_iter().map(Into::into).collect(),
            props: props.into_iter().map(Into::into).collect(),
            resolve: Rc::new(resolve),
        }
    }
}

/// SessionProvider semantics: the empty branch is used exactly when the scope
/// has no selected session; otherwise the children branch is used unchanged.
pub fn render_session_area<T>(
    binding: &StandardSourceBinding,
    empty: impl FnOnce() -> T,
    children: impl FnOnce() -> T,
) -> T {
    if binding.key.is_none() {
        empty()
    } else {
        children()
    }
}

/// Browser `useX` prop-name derivation.
pub fn standard_hook_prop_name(name: &str) -> String {
    let mut output = String::from("use");
    let mut uppercase = true;
    for ch in name.chars() {
        if ch == '-' || ch == '_' || ch == ' ' {
            uppercase = true;
        } else if uppercase {
            output.extend(ch.to_uppercase());
            uppercase = false;
        } else {
            output.push(ch);
        }
    }
    output
}

pub fn validate_contribution(
    descriptor: &SessionSourceDescriptor,
    contribution: &SessionSourceContribution,
) -> Result<(), String> {
    reject_undeclared("hook", &descriptor.hooks, contribution.hooks.keys())?;
    reject_undeclared(
        "keyed hook",
        &descriptor.keyed_hooks,
        contribution.keyed_hooks.keys(),
    )?;
    reject_undeclared("prop", &descriptor.props, contribution.props.keys())?;
    Ok(())
}

fn reject_undeclared<'a>(
    kind: &str,
    declared: &[String],
    values: impl Iterator<Item = &'a String>,
) -> Result<(), String> {
    for name in values {
        if !declared.contains(name) {
            return Err(format!("uiSession.provide: undeclared {kind} '{name}'"));
        }
    }
    Ok(())
}

pub fn materialize(
    binding: &SessionBinding,
    descriptors: &[SessionSourceDescriptor],
) -> Result<StandardSourceBinding, String> {
    let mut hooks = HashMap::new();
    let mut keyed_hooks = HashMap::new();
    let mut props = HashMap::new();
    let mut final_props = HashSet::new();
    for descriptor in descriptors {
        let contribution = (descriptor.resolve)(binding);
        validate_contribution(descriptor, &contribution)?;
        for name in &descriptor.hooks {
            claim("hook", name, &mut final_props)?;
            let value = contribution
                .hooks
                .get(name)
                .ok_or_else(|| format!("uiSession.provide: missing hook '{name}'"))?;
            hooks.insert(name.clone(), Some(value.clone()));
        }
        for name in &descriptor.keyed_hooks {
            claim("keyed hook", name, &mut final_props)?;
            let value = contribution
                .keyed_hooks
                .get(name)
                .ok_or_else(|| format!("uiSession.provide: missing keyed hook '{name}'"))?;
            keyed_hooks.insert(name.clone(), Some(value.clone()));
        }
        for name in &descriptor.props {
            claim("prop", name, &mut final_props)?;
            let value = contribution
                .props
                .get(name)
                .ok_or_else(|| format!("uiSession.provide: missing prop '{name}'"))?;
            props.insert(name.clone(), Some(value.clone()));
        }
    }
    Ok(StandardSourceBinding {
        key: Some(binding.session_id.clone()),
        context: Some(binding.context.clone()),
        hooks,
        keyed_hooks,
        props,
    })
}

pub fn materialize_absent(
    descriptors: &[SessionSourceDescriptor],
) -> Result<StandardSourceBinding, String> {
    let mut hooks = HashMap::new();
    let mut keyed_hooks = HashMap::new();
    let mut props = HashMap::new();
    let mut final_props = HashSet::new();
    for descriptor in descriptors {
        for name in &descriptor.hooks {
            claim("hook", name, &mut final_props)?;
            hooks.insert(name.clone(), None);
        }
        for name in &descriptor.keyed_hooks {
            claim("keyed hook", name, &mut final_props)?;
            keyed_hooks.insert(name.clone(), None);
        }
        for name in &descriptor.props {
            claim("prop", name, &mut final_props)?;
            props.insert(name.clone(), None);
        }
    }
    Ok(StandardSourceBinding {
        key: None,
        context: None,
        hooks,
        keyed_hooks,
        props,
    })
}

fn claim(kind: &str, name: &str, final_props: &mut HashSet<String>) -> Result<(), String> {
    let prop = if kind == "prop" {
        name.to_owned()
    } else {
        standard_hook_prop_name(name)
    };
    if !final_props.insert(prop.clone()) {
        return Err(format!(
            "uiSession.provide: duplicate {kind} '{name}' at prop '{prop}'"
        ));
    }
    Ok(())
}
