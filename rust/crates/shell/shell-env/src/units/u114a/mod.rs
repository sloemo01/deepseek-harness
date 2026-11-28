use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_shell_shell::units::u109b::{DSH_ENV_PREFIX, ManagedEnvironment};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

/// Plugin export name of the TypeScript oracle.
pub const NAME: &str = "shell-env";
/// The oracle plugin has no injected services.
pub const INJECT: &[&str] = &[];
/// Environment variable that overrides the default harness home.
pub const DSH_HOME_ENV: &str = "DSH_HOME";
/// Built-in managed shell marker key.
pub const DSH_SHELL_KEY: &str = "DSH_SHELL";
/// Built-in session identifier key.
pub const DSH_SESSION_ID_KEY: &str = "DSH_SESSION_ID";
/// Built-in profile-name key.
pub const DSH_PROFILE_KEY: &str = "DSH_PROFILE";
/// Built-in profile-directory key.
pub const DSH_PROFILE_DIR_KEY: &str = "DSH_PROFILE_DIR";
/// Built-in installation-directory key.
pub const DSH_INSTALL_DIR_KEY: &str = "DSH_INSTALL_DIR";
/// Built-in Node executable key.
pub const DSH_NODE_EXECUTABLE_KEY: &str = "DSH_NODE_EXECUTABLE";

const RESERVED: &[&str] = &[
    DSH_HOME_ENV,
    DSH_SHELL_KEY,
    DSH_SESSION_ID_KEY,
    DSH_PROFILE_KEY,
    DSH_PROFILE_DIR_KEY,
    DSH_INSTALL_DIR_KEY,
    DSH_NODE_EXECUTABLE_KEY,
];

pub fn resolve_home(
    configured: Option<&Path>,
    environment: Option<&str>,
    home: &Path,
    cwd: &Path,
) -> PathBuf {
    let path = configured
        .map(Path::to_path_buf)
        .or_else(|| {
            environment
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| home.join(".dsh"));
    let path = expand_home_path(&path, home);
    let path = cwd.join(path);
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            component => normalized.push(component),
        }
    }
    normalized
}

/// Expand exactly the tilde prefixes supported by the oracle: `~`, `~/`, and
/// `~\`. Other strings beginning with `~` remain ordinary relative paths.
fn expand_home_path(path: &Path, home: &Path) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        home.join(rest)
    } else {
        path.to_path_buf()
    }
}

/// Compare the ASCII key alphabet as Node's default ICU `localeCompare` does:
/// `_` sorts before digits, digits before uppercase letters. Registration
/// restricts keys to exactly this alphabet, making the comparator total for
/// every legal environment key.
fn compare_env_keys(left: &str, right: &str) -> std::cmp::Ordering {
    fn rank(byte: u8) -> u8 {
        match byte {
            b'_' => 0,
            b'0'..=b'9' => byte - b'0' + 1,
            b'A'..=b'Z' => byte - b'A' + 11,
            _ => u8::MAX,
        }
    }
    left.bytes().map(rank).cmp(right.bytes().map(rank))
}

/// Runtime configuration of the shell-env plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    /// Harness home override exposed as `DSH_HOME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_home: Option<String>,
}

/// Model-visible metadata for one managed `DSH_*` environment variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct BashEnvVariable {
    /// Concise description of the environment fact represented by the variable.
    pub description: String,
}

/// One complete plugin contribution: stable name, declared keys, and resolver.
pub struct BashEnvContributor {
    /// Stable contributor name used in diagnostics and duplicate detection.
    pub name: String,
    /// Complete set of `DSH_*` keys this contributor may return, mapped to metadata.
    pub variables: BTreeMap<String, BashEnvVariable>,
    /// Per-execution resolver. It may return only keys declared in `variables`.
    pub resolver: Arc<dyn Contributor>,
}

/// An enumerable declaration returned by [`ShellEnvironment::list`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct BashEnvVariableInfo {
    /// Contributor that owns the variable.
    pub contributor: String,
    /// Declared `DSH_*` environment variable name.
    pub key: String,
    /// Concise description of the environment fact represented by the variable.
    pub description: String,
}

/// Back-compatible concise name for [`BashEnvVariableInfo`].
pub type Variable = BashEnvVariableInfo;

#[derive(Default)]
pub struct ExecutionFacts<'a> {
    pub session_id: Option<&'a str>,
    pub profile: Option<ProfileFacts<'a>>,
    pub node_executable: Option<&'a Path>,
}

pub struct ProfileFacts<'a> {
    pub name: &'a str,
    pub directory: &'a Path,
    pub install_anchor: &'a Path,
}

pub trait Contributor: Send + Sync {
    fn resolve(&self, facts: &ExecutionFacts<'_>) -> BTreeMap<String, String>;
}

/// Every `ShellEnvError` code of the TypeScript oracle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShellEnvErrorCode {
    /// A contributor returned an undeclared key; the shell command must not run.
    ContributionInvalid,
}

impl ShellEnvErrorCode {
    /// Stable machine-routable code spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ContributionInvalid => "SHELL_ENV_CONTRIBUTION_INVALID",
        }
    }
}

/// Shell environment failure carrying a stable [`ShellEnvErrorCode`].
#[derive(Debug, PartialEq, Eq)]
pub struct ShellEnvError {
    /// Stable machine-routable failure class.
    pub code: ShellEnvErrorCode,
    /// Error type name of the oracle, retained because consumers quote it.
    pub name: &'static str,
    /// Human-readable message naming the contributor and offending key.
    pub message: String,
}

impl ShellEnvError {
    /// Construct one coded shell-env failure.
    pub fn new(message: impl Into<String>, code: ShellEnvErrorCode) -> Self {
        Self {
            code,
            name: "ShellEnvError",
            message: message.into(),
        }
    }
}

impl fmt::Display for ShellEnvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ShellEnvError {}

/// Ordinary registration failure. In TypeScript these validation failures are
/// plain `Error`s; unlike resolver drift they deliberately carry no `code`.
#[derive(Debug, PartialEq, Eq)]
pub struct RegistrationError {
    /// Validation failure message.
    pub message: String,
}

impl RegistrationError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RegistrationError {}

struct Contribution {
    variables: BTreeMap<String, String>,
    resolver: Arc<dyn Contributor>,
}
type Contributions = Mutex<BTreeMap<String, Arc<Contribution>>>;

pub struct Registration {
    registry: Weak<Contributions>,
    name: String,
}
impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            registry
                .lock()
                .expect("shell environment registry")
                .remove(&self.name);
        }
    }
}

pub struct ShellEnvironment {
    home: PathBuf,
    contributors: Arc<Contributions>,
}

impl ShellEnvironment {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            contributors: Arc::default(),
        }
    }

    pub fn register(
        &self,
        name: String,
        variables: BTreeMap<String, String>,
        resolver: Arc<dyn Contributor>,
    ) -> Result<Registration, RegistrationError> {
        let invalid = RegistrationError::new;
        let mut contributions = self
            .contributors
            .lock()
            .expect("shell environment registry");
        if name.trim().is_empty() {
            return Err(invalid(
                "bash env contributor name must be non-empty".into(),
            ));
        }
        if contributions.contains_key(&name) {
            return Err(invalid(format!(
                "bash env contributor \"{name}\" is already registered"
            )));
        }
        for (key, description) in &variables {
            if !valid_key(key) {
                return Err(invalid(format!(
                    "bash env contributor \"{name}\" declared invalid key \"{key}\""
                )));
            }
            if RESERVED.contains(&key.as_str()) {
                return Err(invalid(format!(
                    "bash env contributor \"{name}\" cannot own reserved key \"{key}\""
                )));
            }
            if description.trim().is_empty() {
                return Err(invalid(format!(
                    "bash env contributor \"{name}\" must describe \"{key}\""
                )));
            }
            if let Some((owner, _)) = contributions
                .iter()
                .find(|(_, contribution)| contribution.variables.contains_key(key))
            {
                return Err(invalid(format!(
                    "bash env key \"{key}\" is already owned by contributor \"{owner}\"; contributor \"{name}\" cannot also own it"
                )));
            }
        }
        contributions.insert(
            name.clone(),
            Arc::new(Contribution {
                variables,
                resolver,
            }),
        );
        Ok(Registration {
            registry: Arc::downgrade(&self.contributors),
            name,
        })
    }

    /// Register one complete contributor, mirroring the object-shaped oracle API.
    pub fn register_contributor(
        &self,
        contributor: BashEnvContributor,
    ) -> Result<Registration, RegistrationError> {
        self.register(
            contributor.name,
            contributor
                .variables
                .into_iter()
                .map(|(key, variable)| (key, variable.description))
                .collect(),
            contributor.resolver,
        )
    }

    pub fn collect(&self, facts: &ExecutionFacts<'_>) -> Result<ManagedEnvironment, ShellEnvError> {
        let contributions = self
            .contributors
            .lock()
            .expect("shell environment registry")
            .clone();
        let mut values = ManagedEnvironment::from([
            (DSH_HOME_ENV.into(), self.home.as_os_str().into()),
            (DSH_SHELL_KEY.into(), "1".into()),
        ]);
        if let Some(session_id) = facts.session_id {
            values.insert(DSH_SESSION_ID_KEY.into(), session_id.into());
        }
        if let Some(profile) = &facts.profile {
            values.insert(DSH_PROFILE_KEY.into(), profile.name.into());
            values.insert(
                DSH_PROFILE_DIR_KEY.into(),
                profile.directory.as_os_str().into(),
            );
            let install_dir = profile
                .install_anchor
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            values.insert(DSH_INSTALL_DIR_KEY.into(), install_dir.as_os_str().into());
        }
        if let Some(node) = facts.node_executable {
            values.insert(DSH_NODE_EXECUTABLE_KEY.into(), node.as_os_str().into());
        }
        for (name, contribution) in contributions {
            for (key, value) in contribution.resolver.resolve(facts) {
                if !contribution.variables.contains_key(&key) {
                    return Err(ShellEnvError::new(
                        format!(
                            "bash env contributor \"{name}\" returned undeclared key \"{key}\""
                        ),
                        ShellEnvErrorCode::ContributionInvalid,
                    ));
                }
                values.insert(OsString::from(key), value.into());
            }
        }
        Ok(values)
    }

    pub fn list(&self) -> Vec<Variable> {
        let contributions = self
            .contributors
            .lock()
            .expect("shell environment registry");
        let mut values: Vec<_> = contributions
            .iter()
            .flat_map(|(name, contribution)| {
                contribution
                    .variables
                    .iter()
                    .map(move |(key, description)| Variable {
                        key: key.clone(),
                        contributor: name.clone(),
                        description: description.clone(),
                    })
            })
            .collect();
        values.sort_by(|left, right| compare_env_keys(&left.key, &right.key));
        values
    }
}

/// Load the shell-env plugin core with process ambient home settings.
///
/// Cordis service installation is an integration hook outside this unit; this
/// function performs the oracle `apply` behavior that is platform-neutral:
/// resolve the configured/ambient/default home and construct the registry.
pub fn apply(config: Config) -> ShellEnvironment {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("~"));
    let environment = std::env::var(DSH_HOME_ENV).ok();
    ShellEnvironment::new(resolve_home(
        config.dsh_home.as_deref().map(Path::new),
        environment.as_deref(),
        &home,
        &cwd,
    ))
}

fn valid_key(key: &str) -> bool {
    let Some(suffix) = key.strip_prefix(DSH_ENV_PREFIX) else {
        return false;
    };
    let mut bytes = suffix.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_uppercase())
        && bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    struct SessionContributor(&'static str);
    impl Contributor for SessionContributor {
        fn resolve(&self, facts: &ExecutionFacts<'_>) -> BTreeMap<String, String> {
            facts
                .session_id
                .map(|id| BTreeMap::from([(self.0.into(), id.into())]))
                .unwrap_or_default()
        }
    }

    #[test]
    fn resolves_home_without_treating_blank_ambient_input_as_cwd() {
        let home = Path::new("root/home");
        let cwd = Path::new("root/workspace");
        assert_eq!(
            resolve_home(None, Some(" "), home, Path::new("")),
            home.join(".dsh")
        );
        assert_eq!(
            resolve_home(Some(Path::new("a/../b")), Some("ignored"), home, cwd),
            cwd.join("b")
        );
    }

    #[test]
    fn snapshot_uses_current_facts_and_disposed_contributions_disappear() {
        let registry = ShellEnvironment::new("home".into());
        let facts = ExecutionFacts {
            session_id: Some("session"),
            ..ExecutionFacts::default()
        };
        let variables = || BTreeMap::from([("DSH_EXTRA".into(), "Another session fact".into())]);
        let handle = registry
            .register(
                "session".into(),
                variables(),
                Arc::new(SessionContributor("DSH_EXTRA")),
            )
            .ok()
            .unwrap();
        assert_eq!(registry.list()[0].key, "DSH_EXTRA");
        assert!(
            registry
                .register(
                    "duplicate".into(),
                    variables(),
                    Arc::new(SessionContributor("DSH_EXTRA"))
                )
                .is_err()
        );
        let snapshot = registry.collect(&facts).unwrap();
        assert_eq!(snapshot[OsStr::new("DSH_EXTRA")], "session");
        assert_eq!(snapshot[OsStr::new("DSH_SESSION_ID")], "session");
        assert!(
            !registry
                .collect(&ExecutionFacts::default())
                .unwrap()
                .contains_key(OsStr::new("DSH_EXTRA"))
        );
        drop(handle);
        assert!(registry.list().is_empty());
        let _handle = registry
            .register(
                "broken".into(),
                variables(),
                Arc::new(SessionContributor("DSH_OTHER")),
            )
            .ok()
            .unwrap();
        let error = registry.collect(&facts).unwrap_err();
        assert_eq!(error.code, ShellEnvErrorCode::ContributionInvalid);
        assert_eq!(error.name, "ShellEnvError");
        assert_eq!(
            error.message,
            "bash env contributor \"broken\" returned undeclared key \"DSH_OTHER\""
        );
    }
    #[test]
    fn tilde_expansion_matches_the_oracle_prefixes() {
        let home = Path::new("/root/home");
        let cwd = Path::new("/root/workspace");
        assert_eq!(resolve_home(Some(Path::new("~")), None, home, cwd), home);
        assert_eq!(
            resolve_home(Some(Path::new("~/data")), None, home, cwd),
            home.join("data")
        );
        assert_eq!(
            resolve_home(Some(Path::new("~\\data")), None, home, cwd),
            home.join("data")
        );
        assert_eq!(
            resolve_home(Some(Path::new("~other/data")), None, home, cwd),
            cwd.join("~other/data")
        );
    }

    #[test]
    fn list_uses_node_locale_order_for_legal_ascii_keys() {
        let registry = ShellEnvironment::new("home".into());
        struct Empty;
        impl Contributor for Empty {
            fn resolve(&self, _: &ExecutionFacts<'_>) -> BTreeMap<String, String> {
                BTreeMap::new()
            }
        }
        let _handle = registry
            .register(
                "facts".into(),
                BTreeMap::from([
                    ("DSH_AB".into(), "letters".into()),
                    ("DSH_A_B".into(), "underscore".into()),
                    ("DSH_A0B".into(), "digit".into()),
                ]),
                Arc::new(Empty),
            )
            .unwrap();
        let keys: Vec<_> = registry.list().into_iter().map(|item| item.key).collect();
        assert_eq!(keys, ["DSH_A_B", "DSH_A0B", "DSH_AB"]);
    }
}
