// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/client/ui-shortcuts/src/client/Editor.tsx
pub type EditorInjected = ReferenceInjected;


// source: packages/client/ui-shortcuts/src/client/Editor.tsx
pub type EditorProps = InjectFace;


// source: packages/client/ui-shortcuts/src/client/Reference.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReferenceInjected {
    pub platform: ShortcutPlatform,
    pub runtime: ShortcutsRuntime,
    pub edit: ShortcutsEdit,
    pub recording: ShortcutsRecording,
    #[serde(rename = "describeBinding")]
    pub describe_binding: ShortcutsDescribeBinding,
    pub hooks: serde_json::Value,
}


// source: packages/client/ui-shortcuts/src/client/Reference.tsx
pub type Store = PropsStore;


// source: packages/client/ui-shortcuts/src/client/Reference.tsx
pub type Locale = PropsLocale;


// source: packages/client/ui-shortcuts/src/client/store.ts
pub type State = serde_json::Value;


// source: packages/client/ui-shortcuts/src/client/store.ts
pub type Actions = serde_json::Value;
