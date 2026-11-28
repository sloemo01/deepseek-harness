use dsh_shell_shell::units::u109b::{DSH_ENV_PREFIX, ManagedEnvironment};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

const RESERVED: &[&str] = &[
    "DSH_HOME",
    "DSH_SHELL",
    "DSH_SESSION_ID",
    "DSH_PROFILE",
    "DSH_PROFILE_DIR",
    "DSH_INSTALL_DIR",
    "DSH_NODE_EXECUTABLE",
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
    let path = match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path,
    };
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

#[derive(Debug, PartialEq, Eq)]
pub struct EnvironmentError {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for EnvironmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for EnvironmentError {}

#[derive(Debug, PartialEq, Eq)]
pub struct Variable {
    pub key: String,
    pub contributor: String,
    pub description: String,
}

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
    ) -> Result<Registration, EnvironmentError> {
        let invalid = |message| EnvironmentError {
            code: "SHELL_ENV_CONTRIBUTION_INVALID",
            message,
        };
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

    pub fn collect(
        &self,
        facts: &ExecutionFacts<'_>,
    ) -> Result<ManagedEnvironment, EnvironmentError> {
        let contributions = self
            .contributors
            .lock()
            .expect("shell environment registry")
            .clone();
        let mut values = ManagedEnvironment::from([
            ("DSH_HOME".into(), self.home.as_os_str().into()),
            ("DSH_SHELL".into(), "1".into()),
        ]);
        if let Some(session_id) = facts.session_id {
            values.insert("DSH_SESSION_ID".into(), session_id.into());
        }
        if let Some(profile) = &facts.profile {
            values.insert("DSH_PROFILE".into(), profile.name.into());
            values.insert(
                "DSH_PROFILE_DIR".into(),
                profile.directory.as_os_str().into(),
            );
            let install_dir = profile
                .install_anchor
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            values.insert("DSH_INSTALL_DIR".into(), install_dir.as_os_str().into());
        }
        if let Some(node) = facts.node_executable {
            values.insert("DSH_NODE_EXECUTABLE".into(), node.as_os_str().into());
        }
        for (name, contribution) in contributions {
            for (key, value) in contribution.resolver.resolve(facts) {
                if !contribution.variables.contains_key(&key) {
                    return Err(EnvironmentError {
                        code: "SHELL_ENV_CONTRIBUTION_INVALID",
                        message: format!(
                            "bash env contributor \"{name}\" returned undeclared key \"{key}\""
                        ),
                    });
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
        values.sort_by(|left, right| left.key.cmp(&right.key));
        values
    }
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
        assert_eq!(error.code, "SHELL_ENV_CONTRIBUTION_INVALID");
        assert_eq!(
            error.message,
            "bash env contributor \"broken\" returned undeclared key \"DSH_OTHER\""
        );
    }
}
