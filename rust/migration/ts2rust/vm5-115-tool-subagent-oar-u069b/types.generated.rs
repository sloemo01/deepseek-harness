// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/experimental/tool-subagent-oar/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Config {
    pub providers: std::collections::HashMap<String, String>,
    #[serde(rename = "toolName")]
    pub tool_name: Option<String>,
}
