//! Microphone preference, enumeration reconciliation, and input-meter semantics.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u077a::{
    audio::CaptureDeviceInfo,
    locale::{VoiceLocale, translate},
};

/// An empty id follows the system input; labels store platform names without localized placeholders.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MicrophoneDevice {
    pub id: String,
    pub label: String,
}

/// Validate the browser-persisted preference independently of Host recognition
/// settings. The persisted value must be an object with string `id` and `label`
/// fields; anything else resets to the system input.
pub fn valid_persisted_microphone(value: &dsh_prelude::serde_json::Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.get("id").is_some_and(|v| v.is_string())
            && object.get("label").is_some_and(|v| v.is_string())
    })
}

/// One enumerated audio input after the picker has filtered non-input devices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnumeratedMicrophone {
    pub device_id: String,
    pub group_id: String,
    pub label: String,
}

/// Selection row. `unavailable` is retained only for the selected device (and
/// the system row); unused disconnected devices are removed from the picker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MicrophoneChoice {
    pub id: String,
    pub label: String,
    pub unavailable: bool,
}

/// Result of reconciling one enumeration with the current selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MicrophoneEnumeration {
    pub choices: Vec<MicrophoneChoice>,
    /// Whether the remembered selected input is established as disconnected.
    pub selected_missing: bool,
    /// Whether enumeration identity is hidden strongly enough that absence is
    /// not evidence of disconnection (pre-permission browsers expose empty ids/labels).
    pub identity_known: bool,
}

/// Reconcile browser/native input enumeration exactly as `MicrophonePicker`:
/// replace the default alias with a system row named after the physical input,
/// retain communications as a separate physical choice, retain only the missing
/// selected row in its prior position, and never treat hidden pre-permission
/// identity as disconnection evidence.
pub fn reconcile_microphones(
    inputs: &[EnumeratedMicrophone],
    selected: &MicrophoneDevice,
    active_device: Option<&CaptureDeviceInfo>,
    previous: &[MicrophoneChoice],
) -> MicrophoneEnumeration {
    let known = inputs.is_empty() || inputs.iter().any(|device| !device.label.is_empty());
    let missing = if selected.id.is_empty() {
        inputs.is_empty()
    } else {
        known && !inputs.iter().any(|device| device.device_id == selected.id)
    };
    let system = inputs.iter().find(|device| device.device_id == "default");
    let active_default = if selected.id.is_empty() {
        active_device
    } else {
        None
    };
    let group_id = active_default
        .map(|device| device.group_id.as_str())
        .filter(|group| !group.is_empty())
        .or_else(|| {
            system
                .map(|device| device.group_id.as_str())
                .filter(|group| !group.is_empty())
        });
    let physical_default = group_id.and_then(|group| {
        inputs.iter().find(|device| {
            device.group_id == group
                && device.device_id != "default"
                && device.device_id != "communications"
        })
    });
    let default_label = physical_default
        .map(|device| device.label.as_str())
        .filter(|label| !label.is_empty())
        .or_else(|| {
            active_default
                .map(|device| device.label.as_str())
                .filter(|label| !label.is_empty())
        })
        .or_else(|| {
            system
                .map(|device| device.label.as_str())
                .filter(|label| !label.is_empty())
        })
        .unwrap_or("")
        .to_owned();

    let mut choices = vec![MicrophoneChoice {
        id: String::new(),
        label: default_label,
        unavailable: inputs.is_empty(),
    }];
    choices.extend(
        inputs
            .iter()
            .filter(|device| !device.device_id.is_empty() && device.device_id != "default")
            .map(|device| MicrophoneChoice {
                id: device.device_id.clone(),
                label: device.label.clone(),
                unavailable: false,
            }),
    );

    if !selected.id.is_empty() && !choices.iter().any(|device| device.id == selected.id) {
        let previous_index = previous.iter().position(|device| device.id == selected.id);
        let known_label = previous_index
            .and_then(|index| previous.get(index))
            .map(|device| device.label.clone())
            .unwrap_or_default();
        let insert_at = previous_index.map_or(1, |index| index.max(1));
        choices.insert(
            insert_at.min(choices.len()),
            MicrophoneChoice {
                id: selected.id.clone(),
                label: known_label,
                unavailable: missing,
            },
        );
    }

    MicrophoneEnumeration {
        choices,
        selected_missing: missing,
        identity_known: known,
    }
}

/// Rows actually rendered: unavailable rows survive only while selected or the system row.
pub fn visible_microphone_choices(
    choices: &[MicrophoneChoice],
    selected_id: &str,
) -> Vec<MicrophoneChoice> {
    choices
        .iter()
        .filter(|device| !device.unavailable || device.id == selected_id || device.id.is_empty())
        .cloned()
        .collect()
}

/// Localized option text. System rows never persist their transient physical name;
/// unnamed physical devices use their one-based option index after the system row.
pub fn microphone_display_name(
    device: &MicrophoneChoice,
    index: usize,
    selected: &MicrophoneDevice,
    locale: VoiceLocale,
) -> String {
    let base = if device.id.is_empty() {
        if device.label.is_empty() {
            translate(locale, "systemMicrophone", &[])
        } else {
            translate(locale, "systemMicrophoneNamed", &[("name", &device.label)])
        }
    } else if !device.label.is_empty() {
        device.label.clone()
    } else if device.id == selected.id && !selected.label.is_empty() {
        selected.label.clone()
    } else if index > 0 {
        translate(
            locale,
            "unnamedMicrophone",
            &[("number", &index.to_string())],
        )
    } else {
        translate(locale, "unnamedSelectedMicrophone", &[])
    };
    if device.unavailable {
        format!("{base} — {}", translate(locale, "deviceUnavailable", &[]))
    } else {
        base
    }
}

/// Small snapshot store adequate for the plugin-owned browser preference. The
/// GPUI host integration owns persistence; validation remains in this module so
/// corrupt or structurally invalid values always reset to system input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicrophoneDeviceStore {
    snapshot: MicrophoneDevice,
}

impl Default for MicrophoneDeviceStore {
    fn default() -> Self {
        Self {
            snapshot: MicrophoneDevice::default(),
        }
    }
}

impl MicrophoneDeviceStore {
    pub fn new() -> Self {
        Self::default()
    }
    /// Restore a persisted candidate. Only an object with string `id` and
    /// string `label` survives validation; all other persisted shapes reset.
    pub fn restore(candidate: Option<dsh_prelude::serde_json::Value>) -> Self {
        let snapshot = candidate
            .filter(valid_persisted_microphone)
            .and_then(|value| dsh_prelude::serde_json::from_value(value).ok())
            .unwrap_or_default();
        Self { snapshot }
    }
    pub fn snapshot(&self) -> &MicrophoneDevice {
        &self.snapshot
    }
    pub fn set(&mut self, device: MicrophoneDevice) {
        self.snapshot = if device.id.is_empty() {
            MicrophoneDevice::default()
        } else {
            device
        };
    }
}

/// Storage key used by the browser oracle and retained for native preference compatibility.
pub const MICROPHONE_PREFERENCE_KEY: &str = "dsh.voice-input.microphone";

/// Minimal synchronous key/value persistence seam supplied by the native shell.
pub trait MicrophonePreferenceStorage {
    fn read(&self, key: &str) -> Option<dsh_prelude::serde_json::Value>;
    fn write(&self, key: &str, value: dsh_prelude::serde_json::Value);
}

/// In-memory persistence useful for tests and non-persistent native embeddings.
#[derive(Debug, Default)]
pub struct MemoryMicrophonePreferenceStorage {
    values: std::sync::Mutex<std::collections::BTreeMap<String, dsh_prelude::serde_json::Value>>,
}
impl MicrophonePreferenceStorage for MemoryMicrophonePreferenceStorage {
    fn read(&self, key: &str) -> Option<dsh_prelude::serde_json::Value> {
        self.values.lock().unwrap().get(key).cloned()
    }
    fn write(&self, key: &str, value: dsh_prelude::serde_json::Value) {
        self.values.lock().unwrap().insert(key.to_owned(), value);
    }
}

/// Persistent microphone preference. Reads validate the complete stored JSON
/// shape; writes use the exact oracle key and preserve the system-choice rule
/// that never stores a transient physical default-device label.
pub struct PersistentMicrophoneDeviceStore<S> {
    store: MicrophoneDeviceStore,
    storage: S,
}

impl<S: MicrophonePreferenceStorage> PersistentMicrophoneDeviceStore<S> {
    pub fn new(storage: S) -> Self {
        let candidate = storage.read(MICROPHONE_PREFERENCE_KEY);
        let valid = candidate.as_ref().is_some_and(valid_persisted_microphone);
        let store = MicrophoneDeviceStore::restore(candidate);
        let this = Self { store, storage };
        if !valid {
            this.persist();
        }
        this
    }
    pub fn snapshot(&self) -> &MicrophoneDevice {
        self.store.snapshot()
    }
    pub fn set(&mut self, device: MicrophoneDevice) {
        self.store.set(device);
        self.persist();
    }
    fn persist(&self) {
        self.storage.write(
            MICROPHONE_PREFERENCE_KEY,
            dsh_prelude::serde_json::to_value(self.store.snapshot()).unwrap(),
        );
    }
    pub fn into_storage(self) -> S {
        self.storage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(id: &str, group: &str, label: &str) -> EnumeratedMicrophone {
        EnumeratedMicrophone {
            device_id: id.into(),
            group_id: group.into(),
            label: label.into(),
        }
    }

    #[test]
    fn reconciles_default_physical_name_and_communications() {
        let inputs = vec![
            input("default", "internal", "Default alias"),
            input("internal", "internal", "Built-in microphone"),
            input("communications", "headset", "Communications headset"),
        ];
        let selected = MicrophoneDevice::default();
        let active = CaptureDeviceInfo {
            label: "Fixture microphone".into(),
            group_id: "internal".into(),
        };
        let result = reconcile_microphones(&inputs, &selected, Some(&active), &[]);
        assert_eq!(result.choices[0].label, "Built-in microphone");
        assert!(
            result
                .choices
                .iter()
                .any(|device| device.id == "communications")
        );
        assert!(!result.choices.iter().any(|device| device.id == "default"));
    }

    #[test]
    fn retains_only_missing_selected_device_in_position() {
        let selected = MicrophoneDevice {
            id: "usb".into(),
            label: "USB microphone".into(),
        };
        let previous = vec![
            MicrophoneChoice::default(),
            MicrophoneChoice {
                id: "usb".into(),
                label: "USB microphone".into(),
                unavailable: false,
            },
        ];
        let result = reconcile_microphones(&[], &selected, None, &previous);
        assert!(result.selected_missing);
        assert_eq!(result.choices[1].id, "usb");
        assert!(result.choices[1].unavailable);
        let visible = visible_microphone_choices(&result.choices, "internal");
        assert!(!visible.iter().any(|device| device.id == "usb"));
    }

    #[test]
    fn hidden_identity_does_not_establish_disconnection() {
        let inputs = vec![input("", "", "")];
        let selected = MicrophoneDevice {
            id: "usb".into(),
            label: String::new(),
        };
        let result = reconcile_microphones(&inputs, &selected, None, &[]);
        assert!(!result.selected_missing);
        assert!(!result.identity_known);
    }

    #[test]
    fn localized_names_match_oracle_rules() {
        let device = MicrophoneChoice {
            id: "unnamed".into(),
            label: String::new(),
            unavailable: false,
        };
        let selected = MicrophoneDevice {
            id: "unnamed".into(),
            label: String::new(),
        };
        assert_eq!(
            microphone_display_name(&device, 1, &selected, VoiceLocale::Zh),
            "麦克风 1"
        );
    }

    #[test]
    fn persistent_store_validates_shape_and_uses_oracle_key() {
        let storage = MemoryMicrophonePreferenceStorage::default();
        storage.write(
            MICROPHONE_PREFERENCE_KEY,
            dsh_prelude::serde_json::json!({ "id": "usb", "label": "USB microphone" }),
        );
        let mut store = PersistentMicrophoneDeviceStore::new(storage);
        assert_eq!(store.snapshot().id, "usb");
        store.set(MicrophoneDevice {
            id: String::new(),
            label: "transient physical".into(),
        });
        assert_eq!(
            store.storage.read(MICROPHONE_PREFERENCE_KEY),
            Some(dsh_prelude::serde_json::json!({ "id": "", "label": "" }))
        );

        let storage = MemoryMicrophonePreferenceStorage::default();
        storage.write(
            MICROPHONE_PREFERENCE_KEY,
            dsh_prelude::serde_json::json!({ "id": 3, "label": "USB" }),
        );
        let store = PersistentMicrophoneDeviceStore::new(storage);
        assert_eq!(store.snapshot(), &MicrophoneDevice::default());
        assert_eq!(
            store.storage.read(MICROPHONE_PREFERENCE_KEY),
            Some(dsh_prelude::serde_json::json!({ "id": "", "label": "" }))
        );
    }
}
