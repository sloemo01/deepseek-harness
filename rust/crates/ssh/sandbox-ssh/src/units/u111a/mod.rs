//! Remote process-confinement provider resolved through the shared SSH helper.
//!
//! The oracle service forwards every policy verbatim to the remote `sandbox`
//! method, validates the returned backend facts before exposing them, and
//! fails closed as `SANDBOX_UNAVAILABLE` rather than ever falling back to an
//! unconfined argv. Cancellation is represented by the Rust migration's
//! `CancellationToken` equivalent of an `AbortSignal`.

use dsh_prelude::async_trait;
use dsh_sandbox_sandbox::units::u110b::Policy;
use dsh_ssh_ssh_helper_runtime::units::u106c::{RemoteError, Transport};
use serde::de::{self, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

pub mod locale;

pub use locale::{SshSandboxLocale, get as ssh_sandbox_locale};

/// Lane-local asynchronous cancellation signal with the monotonic lifecycle
/// of a JavaScript `AbortSignal`.
///
/// This is self-contained because the SSH service unit that would own the
/// shared Rust cancellation vocabulary is not yet implemented. It deliberately
/// mirrors the `tokio_util::sync::CancellationToken` API shape used elsewhere
/// in the migration, so integration can replace the type without changing
/// provider control flow.
#[derive(Clone)]
pub struct CancellationToken {
    state: Arc<dsh_prelude::tokio::sync::watch::Sender<bool>>,
}

impl CancellationToken {
    pub fn new() -> Self {
        let (state, _) = dsh_prelude::tokio::sync::watch::channel(false);
        Self {
            state: Arc::new(state),
        }
    }

    pub fn cancel(&self) {
        self.state.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.state.borrow()
    }

    pub async fn cancelled(&self) {
        let mut receiver = self.state.subscribe();
        while !*receiver.borrow() {
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// Error code carried by [`SandboxUnavailableError`].
pub const SANDBOX_UNAVAILABLE: &str = "SANDBOX_UNAVAILABLE";

/// The two confining modes accepted by the TypeScript `SandboxPolicy` type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConfinedSandboxMode {
    ReadOnly,
    WorkspaceWrite,
}

impl ConfinedSandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

/// Exact wire shape of the oracle's `SandboxPolicy`.
///
/// Unlike the current shared migration `Policy` type, optional fields retain
/// presence/absence so the remote service receives the same object the caller
/// supplied. `session_id` is the string form of the branded TypeScript
/// `SessionId`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SandboxPolicy {
    pub mode: ConfinedSandboxMode,
    pub workspace_root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

impl SandboxPolicy {
    pub fn new(mode: ConfinedSandboxMode, workspace_root: impl Into<String>) -> Self {
        Self {
            mode,
            workspace_root: workspace_root.into(),
            additional_writable_roots: None,
            session_id: None,
        }
    }
}

/// Policy representation accepted by [`SshSandboxProvider::confine`].
///
/// The exact lane-local [`SandboxPolicy`] implements this with field presence
/// intact. The shared migration [`Policy`] also implements it so the existing
/// Rust sandbox seam can use this provider before that shared type grows
/// optional-field and session identity support.
pub trait PolicyWire {
    fn mode_string(&self) -> String;
    fn wire_value(&self) -> Value;
}

impl PolicyWire for SandboxPolicy {
    fn mode_string(&self) -> String {
        self.mode.as_str().to_owned()
    }

    fn wire_value(&self) -> Value {
        serde_json::to_value(self).expect("sandbox policy strings always serialize")
    }
}

impl PolicyWire for Policy {
    fn mode_string(&self) -> String {
        self.mode.as_str().to_owned()
    }

    fn wire_value(&self) -> Value {
        json!({
            "mode": self.mode.as_str(),
            "workspaceRoot": self.workspace_root,
            "additionalWritableRoots": self.additional_writable_roots,
        })
    }
}

/// Enforcement completeness returned by the remote host backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxEnforcement {
    Full,
    Partial,
}

/// Evidence identifying failure of the remote sandbox runner before the
/// wrapped command executes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunnerFailureRule {
    pub fatal_signatures: Vec<String>,
    #[serde(
        default,
        deserialize_with = "strict_optional_integer_vec",
        serialize_with = "serialize_optional_integer_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub allowed_exit_codes: Option<Vec<f64>>,
    #[serde(
        default,
        deserialize_with = "strict_optional_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub informational_lines: Option<Vec<String>>,
}

/// Remote argv and backend facts exposed only after strict validation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfinedArgv {
    pub argv: Vec<String>,
    pub enforcement: SandboxEnforcement,
    pub denial_signatures: Vec<String>,
    pub runner_failure_rules: Vec<RunnerFailureRule>,
}

/// Compatibility names used by the first synchronous migration facade.
pub type Enforcement = SandboxEnforcement;
pub type Rule = RunnerFailureRule;
pub type Confinement = ConfinedArgv;

/// Structured fail-closed error produced instead of unconfined execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxUnavailableError {
    mode: String,
    detail: String,
    message: String,
}

impl SandboxUnavailableError {
    pub fn new(mode: impl Into<String>, detail: impl Into<String>) -> Self {
        let mode = mode.into();
        let detail = detail.into();
        let message = unavailable_message(&mode, &detail);
        Self {
            mode,
            detail,
            message,
        }
    }

    pub fn code(&self) -> &'static str {
        SANDBOX_UNAVAILABLE
    }

    pub fn mode(&self) -> &str {
        &self.mode
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SandboxUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SandboxUnavailableError {}

fn unavailable_message(mode: &str, detail: &str) -> String {
    format!(
        "sandbox mode \"{mode}\" is requested but no sandbox backend is usable on this host; \
         refusing to run the command unconfined. Install bubblewrap or run a Landlock-enforcing \
         kernel (Linux), ensure sandbox-exec is usable (macOS), or ensure the ACL \
         restricted-token runner can start (Windows) — otherwise switch the consumer to \
         danger-full-access. Runner failure: {detail}"
    )
}

/// Result of confinement resolution. Cancellation is deliberately distinct:
/// the oracle rethrows the abort reason instead of wrapping it in
/// `SandboxUnavailableError`.
#[derive(Debug)]
pub enum ConfineError {
    Aborted,
    Unavailable(SandboxUnavailableError),
}

impl ConfineError {
    pub fn is_aborted(&self) -> bool {
        matches!(self, Self::Aborted)
    }
}

impl fmt::Display for ConfineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Aborted => f.write_str("confinement aborted"),
            Self::Unavailable(error) => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for ConfineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Aborted => None,
            Self::Unavailable(error) => Some(error),
        }
    }
}

/// Cancellation-aware asynchronous SSH request surface required by the
/// provider. It is the Rust role corresponding to `ctx.ssh.request` in the
/// oracle; schema validation remains owned by this provider.
#[async_trait]
pub trait SshConnection: Send + Sync {
    async fn request(
        &self,
        method: &'static str,
        params: Value,
        signal: Option<&CancellationToken>,
    ) -> Result<Value, RemoteError>;
}

/// Remote argv wrapper that selects and applies the sandbox on the SSH host.
pub struct SshSandboxProvider {
    ssh: Arc<dyn SshConnection>,
}

impl SshSandboxProvider {
    /// Cordis injection metadata from the oracle plugin class.
    pub const INJECT: [&'static str; 1] = ["ssh"];

    pub fn new(ssh: Arc<dyn SshConnection>) -> Self {
        Self { ssh }
    }

    /// Resolve confinement on the same remote host as the filesystem and
    /// subprocess providers. Every call performs a fresh remote request; no
    /// backend facts are cached or replayed.
    pub async fn confine<P>(
        &self,
        argv: &[String],
        policy: &P,
        signal: Option<&CancellationToken>,
    ) -> Result<ConfinedArgv, ConfineError>
    where
        P: PolicyWire + ?Sized,
    {
        throw_if_aborted(signal)?;
        let params = json!({
            "argv": argv,
            "policy": policy.wire_value(),
        });
        let request = self.ssh.request("sandbox", params, signal);
        dsh_prelude::tokio::pin!(request);
        let response = match signal {
            Some(signal) => {
                dsh_prelude::tokio::select! {
                    _ = signal.cancelled() => return Err(ConfineError::Aborted),
                    response = request => response,
                }
            }
            None => request.await,
        };
        match response {
            Ok(raw) => match confinement(raw) {
                Ok(confined) => {
                    throw_if_aborted(signal)?;
                    Ok(confined)
                }
                Err(detail) => Err(fail_or_abort(policy, detail, signal)),
            },
            Err(error) => Err(fail_or_abort(policy, error.to_string(), signal)),
        }
    }
}

fn throw_if_aborted(signal: Option<&CancellationToken>) -> Result<(), ConfineError> {
    if signal.is_some_and(CancellationToken::is_cancelled) {
        Err(ConfineError::Aborted)
    } else {
        Ok(())
    }
}

fn fail_or_abort<P>(policy: &P, detail: String, signal: Option<&CancellationToken>) -> ConfineError
where
    P: PolicyWire + ?Sized,
{
    if signal.is_some_and(CancellationToken::is_cancelled) {
        ConfineError::Aborted
    } else {
        ConfineError::Unavailable(SandboxUnavailableError::new(policy.mode_string(), detail))
    }
}

#[derive(Clone, Debug)]
enum PathSegment {
    Key(&'static str),
    Index(usize),
}

fn path_json(path: &[PathSegment]) -> Value {
    Value::Array(
        path.iter()
            .map(|segment| match segment {
                PathSegment::Key(key) => json!(key),
                PathSegment::Index(index) => json!(index),
            })
            .collect(),
    )
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn invalid_type(expected: &str, received: &str, path: &[PathSegment]) -> Value {
    json!({
        "expected": expected,
        "code": "invalid_type",
        "path": path_json(path),
        "message": format!("Invalid input: expected {expected}, received {received}"),
    })
}

fn invalid_int(path: &[PathSegment]) -> Value {
    json!({
        "expected": "int",
        "format": "safeint",
        "code": "invalid_type",
        "path": path_json(path),
        "message": "Invalid input: expected int, received number",
    })
}

fn invalid_enforcement(path: &[PathSegment]) -> Value {
    json!({
        "code": "invalid_value",
        "values": ["full", "partial"],
        "path": path_json(path),
        "message": "Invalid option: expected one of \"full\"|\"partial\"",
    })
}

fn array_too_small(path: &[PathSegment], minimum: usize) -> Value {
    json!({
        "origin": "array",
        "code": "too_small",
        "minimum": minimum,
        "inclusive": true,
        "path": path_json(path),
        "message": format!("Too small: expected array to have >={minimum} items"),
    })
}

fn integer_too_large(path: &[PathSegment]) -> Value {
    json!({
        "code": "too_big",
        "maximum": 9007199254740991_i64,
        "note": "Integers must be within the safe integer range.",
        "origin": "int",
        "inclusive": true,
        "path": path_json(path),
        "message": "Too big: expected int to be <=9007199254740991",
    })
}

fn integer_too_small(path: &[PathSegment]) -> Value {
    json!({
        "code": "too_small",
        "minimum": -9007199254740991_i64,
        "note": "Integers must be within the safe integer range.",
        "origin": "int",
        "inclusive": true,
        "path": path_json(path),
        "message": "Too small: expected int to be >=-9007199254740991",
    })
}

fn unrecognized_keys(keys: &[String], path: &[PathSegment]) -> Value {
    let rendered = keys
        .iter()
        .map(|key| serde_json::to_string(key).expect("key strings always serialize"))
        .collect::<Vec<_>>()
        .join(", ");
    json!({
        "code": "unrecognized_keys",
        "keys": keys,
        "path": path_json(path),
        "message": if keys.len() == 1 {
            format!("Unrecognized key: {rendered}")
        } else {
            format!("Unrecognized keys: {rendered}")
        },
    })
}

fn validate_string_array(
    value: Option<&Value>,
    path: &[PathSegment],
    minimum: Option<usize>,
    issues: &mut Vec<Value>,
) {
    let Some(value) = value else {
        issues.push(invalid_type("array", "undefined", path));
        return;
    };
    let Value::Array(items) = value else {
        issues.push(invalid_type("array", json_type_name(value), path));
        return;
    };
    for (index, item) in items.iter().enumerate() {
        if !item.is_string() {
            let mut item_path = path.to_vec();
            item_path.push(PathSegment::Index(index));
            issues.push(invalid_type("string", json_type_name(item), &item_path));
        }
    }
    if minimum.is_some_and(|minimum| items.len() < minimum) {
        issues.push(array_too_small(path, minimum.unwrap()));
    }
}

fn validate_optional_string_array(
    value: Option<&Value>,
    path: &[PathSegment],
    issues: &mut Vec<Value>,
) {
    if let Some(value) = value {
        validate_string_array(Some(value), path, None, issues);
    }
}

fn validate_optional_integer_array(
    value: Option<&Value>,
    path: &[PathSegment],
    issues: &mut Vec<Value>,
) {
    let Some(value) = value else { return };
    let Value::Array(items) = value else {
        issues.push(invalid_type("array", json_type_name(value), path));
        return;
    };
    for (index, item) in items.iter().enumerate() {
        let mut item_path = path.to_vec();
        item_path.push(PathSegment::Index(index));
        let Value::Number(number) = item else {
            issues.push(invalid_type("number", json_type_name(item), &item_path));
            continue;
        };
        let number = number
            .as_f64()
            .expect("serde_json numbers are finite f64 values");
        if number.fract() != 0.0 {
            issues.push(invalid_int(&item_path));
        } else if number > 9007199254740991.0 {
            issues.push(integer_too_large(&item_path));
        } else if number < -9007199254740991.0 {
            issues.push(integer_too_small(&item_path));
        }
    }
}

fn validate_runner_rule(rule: &Value, path: &[PathSegment], issues: &mut Vec<Value>) {
    let Value::Object(rule) = rule else {
        issues.push(invalid_type("object", json_type_name(rule), path));
        return;
    };
    let allowed_path = [path, &[PathSegment::Key("allowedExitCodes")]].concat();
    validate_optional_integer_array(rule.get("allowedExitCodes"), &allowed_path, issues);
    let fatal_path = [path, &[PathSegment::Key("fatalSignatures")]].concat();
    validate_string_array(rule.get("fatalSignatures"), &fatal_path, None, issues);
    let informational_path = [path, &[PathSegment::Key("informationalLines")]].concat();
    validate_optional_string_array(rule.get("informationalLines"), &informational_path, issues);
    let unknown = rule
        .keys()
        .filter(|key| {
            !matches!(
                key.as_str(),
                "allowedExitCodes" | "fatalSignatures" | "informationalLines"
            )
        })
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        issues.push(unrecognized_keys(&unknown, path));
    }
}

fn validate_facts(value: &Value) -> Vec<Value> {
    let mut issues = Vec::new();
    let Value::Object(object) = value else {
        issues.push(invalid_type("object", json_type_name(value), &[]));
        return issues;
    };

    validate_string_array(
        object.get("argv"),
        &[PathSegment::Key("argv")],
        Some(1),
        &mut issues,
    );
    let enforcement_path = [PathSegment::Key("enforcement")];
    match object.get("enforcement") {
        Some(Value::String(mode)) if mode == "full" || mode == "partial" => {}
        _ => issues.push(invalid_enforcement(&enforcement_path)),
    }
    validate_string_array(
        object.get("denialSignatures"),
        &[PathSegment::Key("denialSignatures")],
        None,
        &mut issues,
    );
    let rules_path = [PathSegment::Key("runnerFailureRules")];
    match object.get("runnerFailureRules") {
        Some(Value::Array(rules)) => {
            for (index, rule) in rules.iter().enumerate() {
                let mut rule_path = rules_path.to_vec();
                rule_path.push(PathSegment::Index(index));
                validate_runner_rule(rule, &rule_path, &mut issues);
            }
        }
        Some(value) => issues.push(invalid_type("array", json_type_name(value), &rules_path)),
        None => issues.push(invalid_type("array", "undefined", &rules_path)),
    }
    let unknown = object
        .keys()
        .filter(|key| {
            !matches!(
                key.as_str(),
                "argv" | "enforcement" | "denialSignatures" | "runnerFailureRules"
            )
        })
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        issues.push(unrecognized_keys(&unknown, &[]));
    }
    issues
}

/// Validate exactly the strict remote facts shape before exposing argv. The
/// validator reproduces the Zod v4 issue JSON whose string form becomes the
/// `Runner failure` detail in the oracle error.
fn confinement(result: Value) -> Result<ConfinedArgv, String> {
    let issues = validate_facts(&result);
    if !issues.is_empty() {
        return Err(serde_json::to_string_pretty(&Value::Array(issues))
            .expect("validation issues always serialize"));
    }
    serde_json::from_value(result).map_err(|error| error.to_string())
}

fn strict_optional_vec<'de, T, D>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    struct OptionalVecVisitor<T>(PhantomData<T>);

    impl<'de, T> Visitor<'de> for OptionalVecVisitor<T>
    where
        T: Deserialize<'de>,
    {
        type Value = Option<Vec<T>>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an array or an omitted field")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Err(E::custom("expected an array, received null"))
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Err(E::custom("expected an array, received null"))
        }

        fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: Deserializer<'de>,
        {
            Vec::<T>::deserialize(deserializer).map(Some)
        }
    }

    deserializer.deserialize_option(OptionalVecVisitor(PhantomData))
}

fn serialize_optional_integer_vec<S>(
    values: &Option<Vec<f64>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let Some(values) = values else {
        return serializer.serialize_none();
    };
    let mut sequence = serializer.serialize_seq(Some(values.len()))?;
    for value in values {
        if value.fract() == 0.0 && value.abs() <= 9007199254740991.0 {
            sequence.serialize_element(&(*value as i64))?;
        } else {
            sequence.serialize_element(value)?;
        }
    }
    sequence.end()
}

fn strict_optional_integer_vec<'de, D>(deserializer: D) -> Result<Option<Vec<f64>>, D::Error>
where
    D: Deserializer<'de>,
{
    let values = strict_optional_vec::<f64, D>(deserializer)?;
    if values.as_ref().is_some_and(|values| {
        values
            .iter()
            .any(|value| value.fract() != 0.0 || value.abs() > 9007199254740991.0)
    }) {
        Err(de::Error::custom("expected an integer exit code"))
    } else {
        Ok(values)
    }
}

/// Existing synchronous remote-facade integration used by the helper runtime
/// migration. New callers should prefer [`SshSandboxProvider`], which carries
/// cancellation and asynchronous resolution explicitly.
pub struct RemoteSandbox(pub Arc<dyn Transport>);

impl RemoteSandbox {
    pub fn confine(&self, argv: Vec<String>, policy: &Policy) -> Result<ConfinedArgv, RemoteError> {
        let mode = policy.mode.as_str();
        let unavailable = |detail: String| RemoteError {
            code: Some(SANDBOX_UNAVAILABLE.into()),
            message: unavailable_message(mode, &detail),
        };
        let result = self
            .0
            .request("sandbox", policy.wire_value_with_argv(&argv))
            .map_err(|error| unavailable(error.to_string()))?;
        confinement(result).map_err(unavailable)
    }
}

trait ArgvPolicyWire {
    fn wire_value_with_argv(&self, argv: &[String]) -> Value;
}

impl ArgvPolicyWire for Policy {
    fn wire_value_with_argv(&self, argv: &[String]) -> Value {
        json!({
            "argv": argv,
            "policy": self.wire_value(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::tokio::sync::Notify;
    use dsh_ssh_ssh_helper_runtime::units::u106c::RemoteError;
    use std::collections::VecDeque;
    use std::future::Future;
    use std::sync::Mutex;

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn policy() -> SandboxPolicy {
        SandboxPolicy::new(ConfinedSandboxMode::WorkspaceWrite, "/remote/link/..")
    }

    fn complete_facts() -> Value {
        json!({
            "argv": ["/usr/bin/bwrap", "--", "true"],
            "enforcement": "full",
            "denialSignatures": ["EROFS", "EACCES"],
            "runnerFailureRules": [{
                "allowedExitCodes": [1],
                "fatalSignatures": ["bwrap:"],
                "informationalLines": ["notice"]
            }]
        })
    }

    #[test]
    fn validates_strict_remote_facts_without_rejecting_empty_executable_strings() {
        let facts = confinement(complete_facts()).unwrap();
        assert_eq!(facts.enforcement, Enforcement::Full);
        assert_eq!(
            facts.runner_failure_rules[0].allowed_exit_codes,
            Some(vec![1.0])
        );
        assert_eq!(facts.runner_failure_rules[0].fatal_signatures, ["bwrap:"]);

        let empty_string_program = json!({
            "argv": [""],
            "enforcement": "partial",
            "denialSignatures": [],
            "runnerFailureRules": []
        });
        assert_eq!(
            confinement(empty_string_program).unwrap().enforcement,
            Enforcement::Partial
        );

        for malformed in [
            Value::Null,
            json!({}),
            json!({"argv": [], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[]}),
            json!({"argv": ["true"], "enforcement":"unknown", "denialSignatures":[], "runnerFailureRules":[]}),
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[{"fatalSignatures": 1}]}),
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[{"fatalSignatures": [], "allowedExitCodes": null}]}),
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[{"fatalSignatures": [], "allowedExitCodes": [1.5]}]}),
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[{"fatalSignatures": [], "informationalLines": null}]}),
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[{"fatalSignatures": [], "extra": true}]}),
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[], "extra": true}),
        ] {
            assert!(confinement(malformed).is_err());
        }
    }

    #[test]
    fn validation_detail_matches_zod_issue_json() {
        let error = confinement(
            json!({"argv": [], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[]}),
        )
        .unwrap_err();
        assert_eq!(
            error,
            r#"[
  {
    "origin": "array",
    "code": "too_small",
    "minimum": 1,
    "inclusive": true,
    "path": [
      "argv"
    ],
    "message": "Too small: expected array to have >=1 items"
  }
]"#
        );

        let error = confinement(
            json!({"argv": ["true"], "enforcement":"full", "denialSignatures":[], "runnerFailureRules":[{"fatalSignatures": [], "allowedExitCodes": null}]}),
        )
        .unwrap_err();
        assert_eq!(
            error,
            r#"[
  {
    "expected": "array",
    "code": "invalid_type",
    "path": [
      "runnerFailureRules",
      0,
      "allowedExitCodes"
    ],
    "message": "Invalid input: expected array, received null"
  }
]"#
        );
    }

    #[test]
    fn unavailable_error_preserves_oracle_message_and_code() {
        let error = SandboxUnavailableError::new("workspace-write", "remote disconnected");
        assert_eq!(error.code(), SANDBOX_UNAVAILABLE);
        assert_eq!(
            error.message(),
            "sandbox mode \"workspace-write\" is requested but no sandbox backend is usable on this host; refusing to run the command unconfined. Install bubblewrap or run a Landlock-enforcing kernel (Linux), ensure sandbox-exec is usable (macOS), or ensure the ACL restricted-token runner can start (Windows) — otherwise switch the consumer to danger-full-access. Runner failure: remote disconnected"
        );
    }

    #[derive(Default)]
    struct ScriptedConnection {
        responses: Mutex<VecDeque<Result<Value, RemoteError>>>,
        calls: Mutex<Vec<(String, Value, bool)>>,
    }

    #[async_trait]
    impl SshConnection for ScriptedConnection {
        async fn request(
            &self,
            method: &'static str,
            params: Value,
            signal: Option<&CancellationToken>,
        ) -> Result<Value, RemoteError> {
            self.calls
                .lock()
                .unwrap()
                .push((method.to_owned(), params, signal.is_some()));
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted response")
        }
    }

    #[test]
    fn sends_literal_argv_and_policy_and_returns_validated_facts() {
        block_on(async {
            let connection = Arc::new(ScriptedConnection::default());
            connection
                .responses
                .lock()
                .unwrap()
                .push_back(Ok(complete_facts()));
            let provider = SshSandboxProvider::new(connection.clone());
            let argv = vec![
                "/usr/bin/node".to_owned(),
                "-e".to_owned(),
                "console.log(\"shell $() ; quotes\")".to_owned(),
            ];
            let mut exact_policy = policy();
            exact_policy.additional_writable_roots = Some(vec!["/cache".into()]);
            exact_policy.session_id = Some("session-1".into());

            let result = provider.confine(&argv, &exact_policy, None).await.unwrap();
            assert_eq!(result.argv, ["/usr/bin/bwrap", "--", "true"]);
            let (method, params, had_signal) = connection.calls.lock().unwrap()[0].clone();
            assert_eq!(method, "sandbox");
            assert!(!had_signal);
            assert_eq!(
                params,
                json!({
                    "argv": argv,
                    "policy": {
                        "mode": "workspace-write",
                        "workspaceRoot": "/remote/link/..",
                        "additionalWritableRoots": ["/cache"],
                        "sessionId": "session-1"
                    }
                })
            );
        })
    }

    #[test]
    fn omits_absent_optional_policy_fields() {
        block_on(async {
            let connection = Arc::new(ScriptedConnection::default());
            connection
                .responses
                .lock()
                .unwrap()
                .push_back(Ok(complete_facts()));
            let provider = SshSandboxProvider::new(connection.clone());
            provider
                .confine(&["true".into()], &policy(), None)
                .await
                .unwrap();
            assert_eq!(
                connection.calls.lock().unwrap()[0].1["policy"],
                json!({"mode":"workspace-write", "workspaceRoot":"/remote/link/.."})
            );
        })
    }

    #[test]
    fn malformed_remote_facts_and_transport_failures_become_unavailable() {
        block_on(async {
            for response in [
                Ok(Value::Null),
                Err(RemoteError {
                    code: Some("SSH_DISCONNECTED".into()),
                    message: "remote disconnected".into(),
                }),
            ] {
                let connection = Arc::new(ScriptedConnection::default());
                connection.responses.lock().unwrap().push_back(response);
                let provider = SshSandboxProvider::new(connection.clone());
                let error = provider
                    .confine(&["true".into()], &policy(), None)
                    .await
                    .unwrap_err();
                match error {
                    ConfineError::Unavailable(error) => {
                        assert_eq!(error.code(), SANDBOX_UNAVAILABLE);
                        assert_eq!(error.mode(), "workspace-write");
                    }
                    ConfineError::Aborted => {
                        panic!("unrelated failure must not become cancellation")
                    }
                }
                assert_eq!(connection.calls.lock().unwrap().len(), 1);
            }
        })
    }

    #[test]
    fn already_cancelled_confinement_does_not_send_a_request() {
        block_on(async {
            let connection = Arc::new(ScriptedConnection::default());
            let provider = SshSandboxProvider::new(connection.clone());
            let token = CancellationToken::new();
            token.cancel();
            let error = provider
                .confine(&["true".into()], &policy(), Some(&token))
                .await
                .unwrap_err();
            assert!(error.is_aborted());
            assert!(connection.calls.lock().unwrap().is_empty());
        })
    }

    #[derive(Default)]
    struct HangingConnection {
        started: Notify,
        calls: Mutex<usize>,
    }

    #[async_trait]
    impl SshConnection for HangingConnection {
        async fn request(
            &self,
            _: &'static str,
            _: Value,
            _: Option<&CancellationToken>,
        ) -> Result<Value, RemoteError> {
            *self.calls.lock().unwrap() += 1;
            self.started.notify_one();
            std::future::pending::<()>().await;
            unreachable!()
        }
    }

    #[test]
    fn cancellation_wins_while_remote_resolution_is_pending() {
        block_on(async {
            let connection = Arc::new(HangingConnection::default());
            let provider = Arc::new(SshSandboxProvider::new(connection.clone()));
            let token = CancellationToken::new();
            let pending = dsh_prelude::tokio::spawn({
                let provider = provider.clone();
                let token = token.clone();
                async move {
                    let argv = vec!["true".to_owned()];
                    let policy = policy();
                    provider.confine(&argv, &policy, Some(&token)).await
                }
            });
            connection.started.notified().await;
            token.cancel();
            assert!(pending.await.unwrap().unwrap_err().is_aborted());
            assert_eq!(*connection.calls.lock().unwrap(), 1);
        })
    }

    #[test]
    fn serialized_rules_omit_absent_optional_fields() {
        let rule = RunnerFailureRule {
            allowed_exit_codes: None,
            fatal_signatures: vec!["fatal".into()],
            informational_lines: None,
        };
        assert_eq!(
            serde_json::to_value(rule).unwrap(),
            json!({"fatalSignatures":["fatal"]})
        );

        let complete = RunnerFailureRule {
            fatal_signatures: vec!["fatal".into()],
            allowed_exit_codes: Some(vec![1.0]),
            informational_lines: Some(vec!["notice".into()]),
        };
        assert_eq!(
            serde_json::to_string(&complete).unwrap(),
            r#"{"fatalSignatures":["fatal"],"allowedExitCodes":[1],"informationalLines":["notice"]}"#
        );
    }
}
