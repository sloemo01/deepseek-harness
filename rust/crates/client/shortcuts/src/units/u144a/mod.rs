//! Physical-key binding and preference protocol.

mod persistence;
pub use persistence::*;

use std::collections::{BTreeMap, BTreeSet};

use dsh_prelude::{
    serde::{self, Deserialize, Serialize},
    serde_json::{self, Value},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    Desktop,
    Web,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    pub runtime: Runtime,
    pub platform: Platform,
}

impl Profile {
    pub fn key(self) -> &'static str {
        match (self.runtime, self.platform) {
            (Runtime::Desktop, Platform::MacOs) => "desktop:macos",
            (Runtime::Desktop, Platform::Windows) => "desktop:windows",
            (Runtime::Desktop, Platform::Linux) => "desktop:linux",
            (Runtime::Web, Platform::MacOs) => "web:macos",
            (Runtime::Web, Platform::Windows) => "web:windows",
            (Runtime::Web, Platform::Linux) => "web:linux",
        }
    }

    pub fn native_priority(self) -> bool {
        self.runtime == Runtime::Desktop && self.platform != Platform::Linux
    }
}

#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "serde", try_from = "String", into = "String")]
pub struct CommandId(String);

impl CommandId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for CommandId {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let mut components = value.split('.').map(str::bytes);
        let mut first = components.next().ok_or("invalid shortcut command")?;
        let valid_tail = |key: u8| key.is_ascii_alphanumeric() || key == b'-';
        if !first.next().is_some_and(|b| b.is_ascii_lowercase())
            || !first.all(valid_tail)
            || !value.contains('.')
            || !components.all(|mut part| {
                part.next().is_some_and(|b| b.is_ascii_alphabetic()) && part.all(valid_tail)
            })
        {
            return Err("invalid shortcut command");
        }
        Ok(Self(value))
    }
}

impl From<CommandId> for String {
    fn from(id: CommandId) -> Self {
        id.0
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "serde", rename_all = "lowercase")]
pub enum Modifier {
    Control,
    Alt,
    Shift,
    Meta,
    Primary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub code: String,
    #[serde(
        default,
        deserialize_with = "deserialize_second",
        skip_serializing_if = "Option::is_none"
    )]
    pub second_code: Option<String>,
    pub modifiers: Vec<Modifier>,
}

fn deserialize_second<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NormalizedBinding {
    code: String,
    second_code: Option<String>,
    modifiers: BTreeSet<Modifier>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Reserved,
    UnsupportedBrowser,
    ModifierRequired,
    UnsupportedKey,
}

impl Binding {
    pub fn normalize(&self, platform: Platform) -> Result<NormalizedBinding, Issue> {
        if !valid_code(&self.code)
            || self
                .second_code
                .as_deref()
                .is_some_and(|second| second == self.code || !valid_code(second))
        {
            return Err(Issue::UnsupportedKey);
        }
        let (code, second_code) = match &self.second_code {
            Some(second) if second < &self.code => (second.clone(), Some(self.code.clone())),
            _ => (self.code.clone(), self.second_code.clone()),
        };
        Ok(NormalizedBinding {
            code,
            second_code,
            modifiers: self
                .modifiers
                .iter()
                .map(|&modifier| {
                    if modifier == Modifier::Primary {
                        primary(platform)
                    } else {
                        modifier
                    }
                })
                .collect(),
        })
    }
}

impl NormalizedBinding {
    fn contains(&self, key: &str) -> bool {
        self.code == key || self.second_code.as_deref() == Some(key)
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers
            && match (&self.second_code, &other.second_code) {
                (Some(_), Some(_)) => self == other,
                (None, _) => other.contains(&self.code),
                (_, None) => self.contains(&other.code),
            }
    }

    pub fn issue(&self, profile: Profile) -> Option<Issue> {
        use Modifier::*;
        if profile.native_priority() {
            return None;
        }
        if self.second_code.is_some() {
            return Some(Issue::UnsupportedKey);
        }
        let has = |m| self.modifiers.contains(&m);
        if self.modifiers.is_empty() || self.modifiers == BTreeSet::from([Shift]) {
            return Some(Issue::ModifierRequired);
        }
        let mac = profile.platform == Platform::MacOs;
        let primary = has(primary(profile.platform));
        let web = profile.runtime == Runtime::Web;
        let supported_web = self.web_allowed(profile.platform);
        if profile.platform != Platform::Linux
            && (self.modifiers.len() >= 3 || (web && supported_web))
        {
            return None;
        }
        let code = self.code.as_str();
        if matches!(
            code,
            "Escape"
                | "Tab"
                | "Space"
                | "Backspace"
                | "Delete"
                | "ArrowUp"
                | "ArrowDown"
                | "ArrowLeft"
                | "ArrowRight"
        ) || code == "Enter" && !has(Alt)
            || primary
                && matches!(
                    code,
                    "KeyC" | "KeyV" | "KeyX" | "KeyZ" | "KeyY" | "KeyQ" | "KeyH"
                )
            || primary && code == "KeyA" && !has(Shift)
            || !mac && (has(Meta) || has(Alt) && matches!(code, "F4" | "F2"))
            || mac && (has(Control) && has(Meta) || has(Alt) && !primary)
        {
            return Some(Issue::Reserved);
        }
        (web && !supported_web).then_some(Issue::UnsupportedBrowser)
    }

    pub fn web_allowed(&self, platform: Platform) -> bool {
        use Modifier::*;
        if self.second_code.is_some() {
            return false;
        }
        let has = |m| self.modifiers.contains(&m);
        let count = self.modifiers.len();
        let primary = has(primary(platform));
        let code = self.code.as_str();
        if platform != Platform::Linux
            && (count >= 3
                || count == 1
                    && (primary && matches!(code, "Comma" | "Backslash")
                        || has(Control) && code == "Backquote")
                || count == 2 && primary && (has(Alt) || has(Shift)))
        {
            return true;
        }
        primary
            && (count == 1 && code == "Slash"
                || count == 2 && has(Shift) && matches!(code, "Comma" | "Period"))
    }

    pub fn presentation(&self, platform: Platform) -> Presentation {
        use Modifier::*;
        let label = |modifier, mac| match (modifier, mac) {
            (Control, true) => "⌃",
            (Alt, true) => "⌥",
            (Shift, true) => "⇧",
            (Meta, true) => "⌘",
            (Control, false) => "Ctrl",
            (Alt, false) => "Alt",
            (Shift, false) => "Shift",
            (Meta, false) => "Meta",
            (Primary, _) => unreachable!("physical modifiers only"),
        };
        let mut keys = Vec::new();
        for modifier in &self.modifiers {
            if !keys.is_empty() && platform == Platform::Windows {
                keys.push("+".to_string());
            }
            keys.push(label(*modifier, platform == Platform::MacOs).into());
        }
        if !keys.is_empty() && platform == Platform::Windows {
            keys.push("+".to_string());
        }
        keys.push(display_key(&self.code).into());
        let aria = if let Some(second) = &self.second_code {
            keys.push(display_key(second).into());
            None
        } else {
            let mut aria: Vec<_> = self
                .modifiers
                .iter()
                .map(|&m| {
                    if m == Control {
                        "Control"
                    } else {
                        label(m, false)
                    }
                })
                .collect();
            aria.push(if self.code == "Escape" || self.code.starts_with("Arrow") {
                &self.code
            } else {
                display_key(&self.code)
            });
            Some(aria.join("+"))
        };
        Presentation { keys, aria }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

fn primary(platform: Platform) -> Modifier {
    if platform == Platform::MacOs {
        Modifier::Meta
    } else {
        Modifier::Control
    }
}

fn valid_code(code: &str) -> bool {
    match code.as_bytes() {
        [b'K', b'e', b'y', b'A'..=b'Z']
        | [b'D', b'i', b'g', b'i', b't', b'0'..=b'9']
        | [b'F', b'1'..=b'9']
        | [b'F', b'1', b'0'..=b'9']
        | [b'F', b'2', b'0'..=b'4'] => true,
        _ => named_key(code).is_some(),
    }
}

fn display_key(code: &str) -> &str {
    named_key(code).unwrap_or_else(|| {
        code.strip_prefix("Key")
            .or_else(|| code.strip_prefix("Digit"))
            .unwrap_or(code)
    })
}

fn named_key(code: &str) -> Option<&'static str> {
    Some(match code {
        "Slash" => "/",
        "Comma" => ",",
        "Period" => ".",
        "Backslash" => "\\",
        "Backquote" => "`",
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Semicolon" => ";",
        "Quote" => "'",
        "Enter" => "Enter",
        "Escape" => "Esc",
        "Space" => "Space",
        "Tab" => "Tab",
        "Backspace" => "Backspace",
        "Delete" => "Delete",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "serde", rename_all = "camelCase", deny_unknown_fields)]
pub struct Document {
    schema_version: u8,
    profiles: BTreeMap<String, BTreeMap<CommandId, Option<Binding>>>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            schema_version: 1,
            profiles: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    Invalid,
    Future,
}

impl Document {
    pub fn parse(raw: Option<&str>) -> Result<Self, ReadError> {
        let Some(raw) = raw else {
            return Ok(Self::default());
        };
        let value: Value = serde_json::from_str(raw).map_err(|_| ReadError::Invalid)?;
        if value["schemaVersion"]
            .as_f64()
            .is_some_and(|version| version > 2.0)
        {
            return Err(ReadError::Future);
        }
        let document: Self = serde_json::from_value(value).map_err(|_| ReadError::Invalid)?;
        if !matches!(document.schema_version, 1 | 2) {
            return Err(ReadError::Invalid);
        }
        for (profile, overrides) in &document.profiles {
            if !matches!(
                profile.as_str(),
                "desktop:macos"
                    | "desktop:windows"
                    | "desktop:linux"
                    | "web:macos"
                    | "web:windows"
                    | "web:linux"
            ) {
                return Err(ReadError::Invalid);
            }
            for binding in overrides.values().flatten() {
                if document.schema_version == 1 && binding.second_code.is_some()
                    || binding.normalize(Platform::Windows).is_err()
                {
                    return Err(ReadError::Invalid);
                }
            }
        }
        Ok(document)
    }

    pub fn edit(&self, profile: Profile, edit: Edit) -> Self {
        let mut edited = self.clone();
        if profile.native_priority() {
            edited.schema_version = 2;
        }
        let overrides = edited.profiles.entry(profile.key().into()).or_default();
        match edit {
            Edit::Set(id, binding) => {
                overrides.insert(id, binding);
            }
            Edit::Reset(id) => {
                overrides.remove(&id);
            }
            Edit::ResetAll => overrides.clear(),
        }
        edited
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Set(CommandId, Option<Binding>),
    Reset(CommandId),
    ResetAll,
}

#[derive(Clone, Debug)]
pub struct Definition {
    pub id: CommandId,
    pub defaults: BTreeMap<String, Binding>,
    pub fixed: Option<Vec<Binding>>,
}

#[derive(Clone, Debug)]
pub struct Effective {
    pub id: CommandId,
    pub binding: Option<NormalizedBinding>,
    pub modified: bool,
    pub issue: Option<Issue>,
    pub conflicts: Vec<CommandId>,
}

pub fn effective(
    definitions: &[Definition],
    document: &Document,
    profile: Profile,
) -> Vec<Effective> {
    let overrides = document.profiles.get(profile.key());
    let mut rows = Vec::new();
    let mut fixed = Vec::new();
    for definition in definitions {
        if let Some(bindings) = &definition.fixed {
            for binding in bindings {
                if let Ok(binding) = binding.normalize(profile.platform) {
                    fixed.push((&definition.id, binding));
                }
            }
            continue;
        }
        let edited = overrides.and_then(|overrides| overrides.get(&definition.id));
        let candidate = match edited {
            Some(binding) => binding.as_ref(),
            None => definition.defaults.get(profile.key()),
        };
        let resolution = candidate
            .map(|binding| binding.normalize(profile.platform))
            .transpose();
        let (binding, issue) = match resolution {
            Ok(binding) => {
                let issue = binding.as_ref().and_then(|binding| binding.issue(profile));
                (binding, issue)
            }
            Err(issue) => (None, Some(issue)),
        };
        rows.push(Effective {
            id: definition.id.clone(),
            binding,
            modified: edited.is_some(),
            issue,
            conflicts: Vec::new(),
        });
    }
    let conflicts: Vec<_> = rows
        .iter()
        .map(|row| {
            let Some(binding) = &row.binding else {
                return Vec::new();
            };
            let mut ids = BTreeSet::new();
            rows.iter()
                .filter(|other| {
                    other.id != row.id
                        && other.issue.is_none()
                        && (!row.modified || other.modified)
                        && other
                            .binding
                            .as_ref()
                            .is_some_and(|other| binding.overlaps(other))
                })
                .map(|other| &other.id)
                .chain(
                    fixed
                        .iter()
                        .filter(|(_, other)| binding.overlaps(other))
                        .map(|(id, _)| *id),
                )
                .filter(|id| ids.insert(*id))
                .cloned()
                .collect()
        })
        .collect();
    for (row, conflicts) in rows.iter_mut().zip(conflicts) {
        row.conflicts = conflicts;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: Profile = Profile {
        runtime: Runtime::Desktop,
        platform: Platform::MacOs,
    };

    fn id(value: &str) -> CommandId {
        CommandId::try_from(value.to_owned()).unwrap()
    }

    fn binding(key: &str, second: Option<&str>) -> Binding {
        Binding {
            code: key.into(),
            second_code: second.map(str::to_owned),
            modifiers: vec![Modifier::Primary, Modifier::Meta],
        }
    }

    #[test]
    fn chords_canonicalize_and_use_distinct_windows_keycaps() {
        let binding = binding("KeyX", Some("KeyA"));
        let mac = binding.normalize(Platform::MacOs).unwrap();
        assert_eq!(mac.presentation(Platform::MacOs).keys, ["⌘", "A", "X"]);
        assert_eq!(mac.presentation(Platform::MacOs).aria, None);
        let windows = binding.normalize(Platform::Windows).unwrap();
        assert_eq!(
            windows.presentation(Platform::Windows).keys,
            ["Ctrl", "+", "Meta", "+", "A", "X"]
        );
    }

    #[test]
    fn overrides_displace_defaults_and_retain_explicit_unbind() {
        let command = |name, code| Definition {
            id: id(name),
            defaults: BTreeMap::from([(PROFILE.key().into(), binding(code, None))]),
            fixed: None,
        };
        let commands = [
            command("test.first", "KeyA"),
            command("test.second", "KeyB"),
        ];
        let document = Document::default().edit(
            PROFILE,
            Edit::Set(id("test.second"), Some(binding("KeyA", Some("KeyC")))),
        );
        let rows = effective(&commands, &document, PROFILE);
        assert_eq!(rows[0].conflicts, [id("test.second")]);
        assert!(rows[1].conflicts.is_empty());
        let document = document.edit(PROFILE, Edit::Set(id("test.second"), None));
        let rows = effective(&commands, &document, PROFILE);
        assert!(rows[0].conflicts.is_empty());
        assert!(rows[1].modified && rows[1].binding.is_none());
    }

    #[test]
    fn documents_reject_lossy_or_future_versions() {
        assert_eq!(
            Document::parse(Some(r#"{"schemaVersion":3}"#)),
            Err(ReadError::Future)
        );
        assert_eq!(
            Document::parse(Some(
                r#"{"schemaVersion":1,"profiles":{"desktop:macos":{"test.command":{"code":"KeyA","secondCode":"KeyB","modifiers":[]}}}}"#
            )),
            Err(ReadError::Invalid)
        );
        assert_eq!(
            Document::parse(Some(
                r#"{"schemaVersion":2,"profiles":{"desktop:macos":{"test.command":{"code":"KeyA","secondCode":null,"modifiers":[]}}}}"#
            )),
            Err(ReadError::Invalid)
        );
    }
}
