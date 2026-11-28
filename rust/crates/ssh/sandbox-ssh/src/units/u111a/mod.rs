use dsh_sandbox_sandbox::units::u110b::Policy;
use dsh_ssh_ssh_helper_runtime::units::u106c::{RemoteError, Transport};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Enforcement {
    Full,
    Partial,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub allowed_exit_codes: Option<Vec<i32>>,
    pub fatal_signatures: Vec<String>,
    pub informational_lines: Option<Vec<String>>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Confinement {
    pub argv: Vec<String>,
    pub enforcement: Enforcement,
    pub denial_signatures: Vec<String>,
    pub runner_failure_rules: Vec<Rule>,
}

pub struct RemoteSandbox(pub Arc<dyn Transport>);
impl RemoteSandbox {
    pub fn confine(&self, argv: Vec<String>, policy: &Policy) -> Result<Confinement, RemoteError> {
        let mode = policy.mode.as_str();
        let unavailable = |detail| RemoteError {
            code: Some("SANDBOX_UNAVAILABLE".into()),
            message: format!("sandbox mode \"{mode}\" is unavailable on the SSH host: {detail}"),
        };
        let result = self.0.request("sandbox", json!({"argv":argv,"policy":{
            "mode":mode,"workspaceRoot":policy.workspace_root,"additionalWritableRoots":policy.additional_writable_roots
        }})).map_err(|error| unavailable(error.to_string()))?;
        confinement(result).map_err(unavailable)
    }
}

fn confinement(result: serde_json::Value) -> Result<Confinement, String> {
    let facts: Confinement = serde_json::from_value(result).map_err(|error| error.to_string())?;
    if facts.argv.first().is_none_or(String::is_empty) {
        return Err("remote sandbox returned no executable".into());
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_missing_wrappers_and_preserves_remote_enforcement_facts() {
        let reply = |argv| json!({"argv":argv,"enforcement":"partial","denialSignatures":["deny"],"runnerFailureRules":[{"fatalSignatures":["fatal"]}]});
        let facts = confinement(reply(vec!["remote-sandbox"])).unwrap();
        assert_eq!(facts.enforcement, Enforcement::Partial);
        assert_eq!(facts.runner_failure_rules[0].fatal_signatures, ["fatal"]);
        assert!(confinement(reply(vec![])).is_err());
        assert!(confinement(json!({})).is_err());
    }
}
