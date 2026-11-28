//! Platform-neutral context-menu data types and pure transformations.

use std::{collections::BTreeMap, fmt, rc::Rc};

use dsh_prelude::{
    futures::future::LocalBoxFuture,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};

/// Pointer position in CSS-independent native pixels. Keyboard gestures use the trigger's bottom edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MenuPoint {
    pub x: f64,
    pub y: f64,
}

/// Captured target. The TypeScript target map is merge-extensible, so the native
/// representation keeps the extension payload as JSON while preserving `kind` as its discriminator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContextMenuTarget {
    pub kind: String,
    pub value: Value,
}

impl ContextMenuTarget {
    pub fn new(kind: impl Into<String>, value: Value) -> Self {
        Self {
            kind: kind.into(),
            value,
        }
    }
}

/// Keyed icon renderer key and optional image URL captured with the action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContextMenuIcon {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

/// Client presentation fields of one resolved menu action.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MenuActionView {
    pub id: String,
    pub label: String,
    /// Command identity for live shortcut display only; selection still invokes this action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<ContextMenuIcon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub danger: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separator_before: Option<bool>,
    /// Render after component contributions in the shared popup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_content: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<MenuActionView>>,
}

/// Result of an action callback. `Err(())` is the native rejection signal; the
/// original error object is intentionally not user-visible in this package.
pub type MenuRunFuture = LocalBoxFuture<'static, Result<(), ()>>;
/// Action callback captured by a contribution.
pub type MenuRun = Rc<dyn Fn() -> MenuRunFuture>;

/// Construct a synchronous infallible action callback.
pub fn sync_run(run: impl Fn() + 'static) -> MenuRun {
    Rc::new(move || {
        run();
        Box::pin(async { Ok(()) })
    })
}

/// Construct a synchronous fallible action callback.
pub fn sync_fallible_run(run: impl Fn() -> Result<(), ()> + 'static) -> MenuRun {
    Rc::new(move || {
        let result = run();
        Box::pin(async move { result })
    })
}

/// A contribution action: presentation plus ownership-only execution metadata.
#[derive(Clone)]
pub struct MenuAction {
    pub id: String,
    pub label: String,
    pub command_id: Option<String>,
    pub disabled: Option<bool>,
    pub icon: Option<ContextMenuIcon>,
    pub danger: Option<bool>,
    pub separator_before: Option<bool>,
    pub after_content: Option<bool>,
    pub children: Option<Vec<MenuAction>>,
    /// Localized operation and recovery guidance when execution rejects.
    pub failure_label: Option<String>,
    /// Execute against the captured target. Rejection produces visible failure feedback.
    pub run: Option<MenuRun>,
}

impl fmt::Debug for MenuAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MenuAction")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("command_id", &self.command_id)
            .field("disabled", &self.disabled)
            .field("icon", &self.icon)
            .field("danger", &self.danger)
            .field("separator_before", &self.separator_before)
            .field("after_content", &self.after_content)
            .field("children", &self.children)
            .field("failure_label", &self.failure_label)
            .field("run", &self.run.as_ref().map(|_| "<run>"))
            .finish()
    }
}

impl MenuAction {
    /// Create one presentation-only action.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            command_id: None,
            disabled: None,
            icon: None,
            danger: None,
            separator_before: None,
            after_content: None,
            children: None,
            failure_label: None,
            run: None,
        }
    }
}

/// Effective shortcut facts needed by the menu row. The full command catalog is owned elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuShortcut {
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

/// Catalog projection required by `menuEntries`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutCatalogEntry {
    pub id: String,
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

/// Native equivalent of the primitive `MenuEntry` union used by this package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        id: String,
        label: String,
        shortcut: Option<MenuShortcut>,
        disabled: Option<bool>,
        danger: Option<bool>,
        icon: Option<ContextMenuIcon>,
        submenu: Option<Vec<MenuEntry>>,
    },
    Separator {
        id: String,
    },
}

/// Convert resolved action presentation to primitive menu entries. A
/// `separatorBefore` row emits its hairline immediately before the row, and the
/// transformation recurses through submenu metadata unchanged.
pub fn menu_entries(
    actions: &[MenuActionView],
    catalog: &[ShortcutCatalogEntry],
) -> Vec<MenuEntry> {
    actions
        .iter()
        .flat_map(|action| {
            let shortcut = catalog
                .iter()
                .find(|entry| Some(entry.id.as_str()) == action.command_id.as_deref())
                .map(|entry| MenuShortcut {
                    keys: entry.keys.clone(),
                    aria: entry.aria.clone(),
                });
            let item = MenuEntry::Item {
                id: action.id.clone(),
                label: action.label.clone(),
                shortcut,
                disabled: action.disabled,
                danger: action.danger,
                icon: action.icon.clone(),
                submenu: action
                    .children
                    .as_deref()
                    .map(|children| menu_entries(children, catalog)),
            };
            if action.separator_before == Some(true) {
                vec![
                    MenuEntry::Separator {
                        id: format!("{}:separator", action.id),
                    },
                    item,
                ]
            } else {
                vec![item]
            }
        })
        .collect()
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .map(|(key, value)| (key.clone(), canonical_json(value)))
                .collect::<BTreeMap<_, _>>()
                .into_iter()
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        _ => value.clone(),
    }
}

/// Preparation budget while the Host sends none.
pub const DEFAULT_RESOLUTION_TIMEOUT_MS: u64 = 1000;

/// Validated plugin configuration shared by the Host and Client faces.
/// The browser consumes the volatile preparation budget through a live getter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContextMenuConfig {
    /// Maximum time in milliseconds to prepare each contribution before omitting it.
    pub resolution_timeout_ms: u64,
}

impl Default for ContextMenuConfig {
    fn default() -> Self {
        Self {
            resolution_timeout_ms: DEFAULT_RESOLUTION_TIMEOUT_MS,
        }
    }
}

impl ContextMenuConfig {
    /// The schema is a positive natural number; zero and non-integral Host input is invalid.
    pub fn validate(self) -> Result<Self, &'static str> {
        if self.resolution_timeout_ms == 0 {
            Err("resolutionTimeoutMs must be a positive natural number")
        } else {
            Ok(self)
        }
    }
}

/// Canonical JSON identity for repeated pointer and keyboard gestures. Object
/// keys are recursively sorted; array order remains significant.
pub fn menu_target_key(target: &ContextMenuTarget) -> String {
    serde_json::to_string(&canonical_json(
        &serde_json::to_value(target).unwrap_or(Value::Null),
    ))
    .unwrap_or_default()
}

/// JavaScript `encodeURIComponent`: every UTF-8 byte outside the documented
/// unreserved set becomes an uppercase percent escape.
pub fn encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::new();
    for byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            encoded.push(*byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    encoded
}

/// Host entry behavior. The Host intentionally owns no runtime menu behavior;
/// validation is the whole operation, and the validated volatile value is
/// synced to the Client by the host integration layer.
pub fn apply_host(config: ContextMenuConfig) -> Result<(), &'static str> {
    config.validate().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn target_keys_sort_objects_recursively_but_preserve_arrays() {
        let first: ContextMenuTarget = serde_json::from_value(json!({
            "kind":"nested",
            "value":{"id":"a","data":{"a":1,"b":["x",null]}}
        }))
        .unwrap();
        let second =
            ContextMenuTarget::new("nested", json!({"data":{"b":["x",null],"a":1},"id":"a"}));
        assert_eq!(menu_target_key(&first), menu_target_key(&second));
        let reordered =
            ContextMenuTarget::new("nested", json!({"id":"a","data":{"a":1,"b":[null,"x"]}}));
        assert_ne!(menu_target_key(&first), menu_target_key(&reordered));
    }

    #[test]
    fn uri_encoding_matches_javascript_escaping() {
        assert_eq!(encode_uri_component("a/b c%中"), "a%2Fb%20c%25%E4%B8%AD");
        assert_eq!(encode_uri_component("-_.!~*'()"), "-_.!~*'()");
    }

    #[test]
    fn entries_insert_separators_and_recurse_shortcuts() {
        let actions = vec![MenuActionView {
            id: "provider/parent".into(),
            label: "Parent".into(),
            separator_before: Some(true),
            children: Some(vec![MenuActionView {
                command_id: Some("session.rename".into()),
                id: "provider/parent/child".into(),
                label: "Child".into(),
                ..Default::default()
            }]),
            ..Default::default()
        }];
        let entries = menu_entries(
            &actions,
            &[ShortcutCatalogEntry {
                id: "session.rename".into(),
                keys: vec!["⌘R".into()],
                aria: Some("Meta+R".into()),
            }],
        );
        assert!(matches!(entries[0], MenuEntry::Separator { .. }));
        let MenuEntry::Item { submenu, .. } = &entries[1] else {
            panic!("second entry is the row")
        };
        let Some(MenuEntry::Item { shortcut, .. }) = submenu.as_ref().and_then(|v| v.first())
        else {
            panic!("child row")
        };
        assert_eq!(shortcut.as_ref().unwrap().aria.as_deref(), Some("Meta+R"));
    }
    #[test]
    fn host_config_is_positive_and_defaults_to_one_second() {
        assert_eq!(ContextMenuConfig::default().resolution_timeout_ms, 1000);
        assert!(apply_host(ContextMenuConfig::default()).is_ok());
        assert!(
            apply_host(ContextMenuConfig {
                resolution_timeout_ms: 0
            })
            .is_err()
        );
    }
}
