//! The guard a forked child's own scoped tool runtime runs before every dispatch.
//!
//! Migration of `host/fork-tool-guard.ts`. The guard is registered on one child's context, so it
//! speaks for that child alone: it refuses anything the ceiling does not permit, and it decides
//! paths through the host's real filesystem authorization rather than by comparing strings or
//! trusting a tool name. A refusal is monotonic — nothing downstream can turn it back into an
//! allow.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::units::u049d::fork::{
    ForkCeiling, ForkToolDecision, ForkToolDenial, ForkToolRefusal, LiveshareForkDeniedCode,
    fork_tool_decision, fork_tool_denial, outside_workspace_denial,
};

/// One tool execution as the runtime presents it to a guard.
#[derive(Clone, Debug)]
pub struct ForkToolExecution {
    /// Tool being dispatched, as the harness names it.
    pub name: String,
    /// Parsed arguments the tool will receive.
    pub arguments: Value,
    /// Agent the call runs on behalf of, which identifies the child. Opaque to the guard; the
    /// `child_of` port interprets it.
    pub agent: Option<Value>,
    /// Per-execution identity the runtime assigns. The model-facing call id is caller-supplied
    /// and reusable, so a verdict keyed on it could be replayed by another call; this token is
    /// the runtime's own handle for exactly one execution.
    pub token: Option<u64>,
    /// Turn this execution serves, as the driving loop reported it; absent when it serves none.
    pub turn: Option<u64>,
}

/// Host services the guard needs; none of them is a guess the guard could make itself.
pub struct ForkToolGuardPorts {
    /// Child session one execution belongs to, or None when it cannot be attributed.
    pub child_of: Box<dyn Fn(&ForkToolExecution) -> Option<String> + Send + Sync>,
    /// Whether that child's execution limit is installed on this host.
    pub enforcement_installed: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// Whether the definition about to run is one this host vouches for.
    ///
    /// A child's scope can register its own tool, and a scope-local registration shadows the
    /// deployment's one under the same name, so the executed name is not evidence of what will
    /// run. The host vouches for the deployment's own definition and for the ones it installed
    /// into this child's scope itself; anything else is refused before the ceiling considers
    /// the name.
    pub tool_is_trusted: Box<dyn Fn(&str, &str) -> bool + Send + Sync>,
    /// Whether this exact execution already had that path authorized.
    ///
    /// The host answers this from the asynchronous resolution it performed for this token,
    /// never from a string comparison here, so a symlink, a relative escape, or an encoded
    /// separator is decided by the same code that would open the file. A missing token or a
    /// missing verdict is a refusal.
    pub authorize_read_path: Box<dyn Fn(&str, &str, Option<u64>) -> bool + Send + Sync>,
}

/// Ceiling decision for one tool name, and the paths its arguments name.
pub struct ForkToolGuardRequest {
    /// Child the execution belongs to.
    pub child_session_id: String,
    /// Tool name.
    pub tool: String,
    /// Paths the arguments name, or None when they could not be established.
    ///
    /// None is not "no paths": a tool whose arguments could not be interpreted, `grep` falling
    /// back to its default directory, or a locally registered tool reusing a name all mean the
    /// paths are unknown, and an unknown path set is refused rather than treated as empty.
    pub paths: Option<Vec<String>>,
    /// Whether the tool declares that it touches no filesystem at all.
    pub no_file_effect: bool,
    /// Runtime handle of this exact execution, which the authorization must be bound to.
    pub token: Option<u64>,
}

fn refuse(code: ForkToolRefusal, message: impl Into<String>) -> ForkToolDecision {
    ForkToolDecision::Refused {
        code,
        message: message.into(),
    }
}

/// Decide one tool execution for one child.
///
/// A name this child's own scope registered is refused before the ceiling reads it, so shadowing
/// a permitted name cannot smuggle in a different tool. A permitted read tool is then allowed
/// only when every path it names is authorized; a tool whose effect cannot be established, or
/// whose paths cannot be authorized, is refused rather than allowed by default. An empty path
/// set is not evidence of no paths: it is allowed only when the tool itself declares that it has
/// no filesystem effect, so an unparsed argument list cannot slip through.
pub fn decide_fork_tool_use(
    ceiling: Option<&ForkCeiling>,
    request: &ForkToolGuardRequest,
    tool_is_trusted: &dyn Fn(&str, &str) -> bool,
    authorize_read_path: &dyn Fn(&str, &str, Option<u64>) -> bool,
) -> ForkToolDecision {
    let decision = fork_tool_decision(
        ceiling,
        &crate::units::u049d::fork::ForkToolRequest {
            child_session_id: request.child_session_id.clone(),
            session_id: request.child_session_id.clone(),
            tool: request.tool.clone(),
        },
    );
    if !matches!(decision, ForkToolDecision::Allowed) {
        return decision;
    }
    if !tool_is_trusted(&request.child_session_id, &request.tool) {
        return refuse(
            ForkToolRefusal::ToolNotPermitted,
            format!(
                "a fork may not use {}, which this host did not install",
                request.tool
            ),
        );
    }
    let Some(paths) = request.paths.as_ref() else {
        return refuse(
            ForkToolRefusal::PathsUnknown,
            "a fork may not run a tool whose paths could not be established",
        );
    };
    if paths.is_empty() && !request.no_file_effect {
        return refuse(
            ForkToolRefusal::PathsUnknown,
            "a fork may not run a tool whose filesystem effect could not be established",
        );
    }
    for path in paths {
        if !authorize_read_path(&request.child_session_id, path, request.token) {
            return refuse(
                ForkToolRefusal::PathOutsideWorkspace,
                "a fork may only read inside the workspace it was granted",
            );
        }
    }
    ForkToolDecision::Allowed
}

/// The recorded code for each grant refusal a fork tool decision names; a path outside the
/// workspace is a filesystem refusal instead.
fn refusal_code(code: ForkToolRefusal) -> LiveshareForkDeniedCode {
    match code {
        ForkToolRefusal::CeilingUninstalled => LiveshareForkDeniedCode::LimitsUninstalled,
        ForkToolRefusal::ToolNotPermitted => LiveshareForkDeniedCode::ToolNotPermitted,
        ForkToolRefusal::ChildMismatch => LiveshareForkDeniedCode::ChildMismatch,
        ForkToolRefusal::PathsUnknown => LiveshareForkDeniedCode::PathsUnknown,
        ForkToolRefusal::PathOutsideWorkspace => {
            unreachable!("a path refusal is a filesystem denial, never a grant code")
        }
    }
}

/// How one execution's arguments name its filesystem effect.
pub struct ForkToolDescription {
    /// The paths it touches, or None when they cannot be established.
    pub paths: Option<Vec<String>>,
    /// Whether it touches no filesystem at all.
    pub no_file_effect: bool,
}

/// Build the guard one child's tool runtime registers.
///
/// The returned closure matches the tool runtime's guard shape structurally — a denial with its
/// error identity, or None — so the host registers it on the child's own context without this
/// crate depending on the tool runtime. It refuses whenever the child cannot be attributed.
pub fn fork_tool_guard(
    ports: Arc<ForkToolGuardPorts>,
    ceiling_of: impl Fn(&str) -> Option<ForkCeiling> + Send + Sync + 'static,
    describe: impl Fn(&ForkToolExecution) -> ForkToolDescription + Send + Sync + 'static,
) -> impl Fn(&ForkToolExecution) -> Option<ForkToolDenial> + Send + Sync {
    move |execution| {
        // An execution this guard cannot attribute to a child is refused: the guard speaks for
        // children, and an unattributed call is not one it can vouch for.
        let Some(child_session_id) = (ports.child_of)(execution) else {
            return Some(fork_tool_denial(
                "a fork may not act without a child session",
                LiveshareForkDeniedCode::ChildUnknown,
            ));
        };
        if !(ports.enforcement_installed)(&child_session_id) {
            return Some(fork_tool_denial(
                "read-only execution limits are not installed for this fork",
                LiveshareForkDeniedCode::LimitsUninstalled,
            ));
        }
        let description = describe(execution);
        let decision = decide_fork_tool_use(
            ceiling_of(&child_session_id).as_ref(),
            &ForkToolGuardRequest {
                child_session_id: child_session_id.clone(),
                tool: execution.name.clone(),
                paths: description.paths,
                no_file_effect: description.no_file_effect,
                token: execution.token,
            },
            &ports.tool_is_trusted,
            &ports.authorize_read_path,
        );
        match decision {
            ForkToolDecision::Allowed => None,
            ForkToolDecision::Refused { code, message } => {
                if code == ForkToolRefusal::PathOutsideWorkspace {
                    Some(outside_workspace_denial(message))
                } else {
                    Some(fork_tool_denial(message, refusal_code(code)))
                }
            }
        }
    }
}

/// The asynchronous producer that writes one execution's path verdict before the guard runs.
pub type VerdictSource =
    Box<dyn Fn(&ForkToolExecution) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

/// The guard closure registered on one child's context.
pub type ChildGuard = Arc<dyn Fn(&ForkToolExecution) -> Option<ForkToolDenial> + Send + Sync>;

type DisposeFn = Arc<dyn Fn() + Send + Sync>;

/// Host services one child-scoped guard installation needs.
pub struct ChildEnforcementPorts<C> {
    /// The child's own scoped context, or None when this host cannot reach it.
    pub context_of: Box<dyn Fn(&str) -> Option<C> + Send + Sync>,
    /// Register the guard on that context.
    ///
    /// The runtime returns its own disposer; returning None means nothing was registered, and
    /// the installation must not be recorded as installed.
    pub register_guard:
        Box<dyn Fn(&C, ChildGuard) -> Option<Box<dyn FnOnce() + Send>> + Send + Sync>,
    /// Record that this child's limit is installed; false when this host never recorded that
    /// child.
    pub record_enforcement: Box<dyn Fn(&str, &ForkCeiling) -> bool + Send + Sync>,
    /// Drop that record when the installation is released, so the child refuses again.
    pub release_enforcement: Box<dyn Fn(&str) + Send + Sync>,
    /// Register the async producer that writes this execution's path verdict before the guard
    /// runs.
    ///
    /// Verified paths live there, keyed by the runtime's per-execution token, so the synchronous
    /// guard only ever consumes a verdict produced by the real resolution for that same
    /// execution.
    pub register_verdict_source:
        Box<dyn Fn(&C, VerdictSource) -> Option<Box<dyn FnOnce() + Send>> + Send + Sync>,
}

struct Installation {
    id: u64,
    guard: ChildGuard,
    dispose: DisposeFn,
}

/// One context's persistent guard and its replaceable enforcement installation.
struct ChildGuardOwner {
    /// Whether the persistent delegating guard is registered on the context. Scope teardown owns
    /// its removal; the disposer is retained here for exactly that lifetime.
    persistent_dispose: Option<Box<dyn FnOnce() + Send>>,
    installation: Option<Installation>,
}

/// The verdict disposer one installation releases exactly once.
struct InstallationVerdicts {
    dispose: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The enforcement installer one host owns.
///
/// TypeScript hangs the per-context owner on the context object itself so an inherited context
/// can never reuse its ancestor's guard owner; Rust keys the same owners by context identity
/// inside this installer, which is the same one-owner-per-context invariant.
pub struct ChildEnforcementInstaller<C: std::hash::Hash + Eq + Clone + Send + 'static> {
    owners: Mutex<HashMap<C, Arc<Mutex<ChildGuardOwner>>>>,
    next_installation_id: std::sync::atomic::AtomicU64,
}

impl<C: std::hash::Hash + Eq + Clone + Send + 'static> Default for ChildEnforcementInstaller<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: std::hash::Hash + Eq + Clone + Send + 'static> ChildEnforcementInstaller<C> {
    pub fn new() -> Self {
        Self {
            owners: Mutex::new(HashMap::new()),
            next_installation_id: std::sync::atomic::AtomicU64::new(1),
        }
    }

    fn owner_for(&self, context: &C) -> Arc<Mutex<ChildGuardOwner>> {
        self.owners
            .lock()
            .expect("child enforcement owners poisoned")
            .entry(context.clone())
            .or_insert_with(|| {
                Arc::new(Mutex::new(ChildGuardOwner {
                    persistent_dispose: None,
                    installation: None,
                }))
            })
            .clone()
    }

    /// Install one child's execution limit and return its disposer.
    ///
    /// The child context owns one persistent guard. Reinstallation replaces its verdict source
    /// and decision together, without retaining the previous installation's path verdicts.
    /// Calls fail closed while no installation is published, including registration failure and
    /// release.
    ///
    /// The enforcement record is written only after both runtime registrations succeed. Release
    /// drops that record and the verdict producer, but leaves the context's guard registered;
    /// an obsolete disposer cannot release a successor. Scope teardown owns the persistent
    /// guard's removal.
    pub fn install_child_enforcement(
        &self,
        child_session_id: &str,
        ceiling: &ForkCeiling,
        guard: ChildGuard,
        verdict_source: VerdictSource,
        ports: &Arc<ChildEnforcementPorts<C>>,
    ) -> Option<Box<dyn FnOnce() + Send>> {
        let context = (ports.context_of)(child_session_id)?;
        let owner = self.owner_for(&context);
        // Reinstallation disposes the previous installation first: its path verdicts never leak
        // into the successor, and the release is identity-checked inside the shared dispose.
        let previous = {
            owner
                .lock()
                .expect("child guard owner poisoned")
                .installation
                .as_ref()
                .map(|installation| installation.dispose.clone())
        };
        if let Some(dispose) = previous {
            dispose();
        }
        let dispose_verdicts = (ports.register_verdict_source)(&context, verdict_source)?;
        let first_install = {
            owner
                .lock()
                .expect("child guard owner poisoned")
                .persistent_dispose
                .is_none()
        };
        if first_install {
            // The persistent guard reads the owner's current installation at dispatch time, so a
            // missing installation fails closed and a replacement takes effect immediately.
            let owner_for_delegate = owner.clone();
            let delegating: ChildGuard = Arc::new(move |execution| {
                let current = {
                    owner_for_delegate
                        .lock()
                        .expect("child guard owner poisoned")
                        .installation
                        .as_ref()
                        .map(|installation| installation.guard.clone())
                };
                match current {
                    Some(guard) => guard(execution),
                    None => Some(fork_tool_denial(
                        "read-only execution limits are not installed for this fork",
                        LiveshareForkDeniedCode::LimitsUninstalled,
                    )),
                }
            });
            match (ports.register_guard)(&context, delegating) {
                Some(dispose) => {
                    owner
                        .lock()
                        .expect("child guard owner poisoned")
                        .persistent_dispose = Some(dispose);
                }
                None => {
                    dispose_verdicts();
                    return None;
                }
            }
        }
        if !(ports.record_enforcement)(child_session_id, ceiling) {
            dispose_verdicts();
            return None;
        }
        let installation_id = self
            .next_installation_id
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let verdicts = Arc::new(InstallationVerdicts {
            dispose: Mutex::new(Some(dispose_verdicts)),
        });
        // The one dispose closure both the owner and the caller hold. Its identity check makes
        // it idempotent and keeps an obsolete disposer from releasing a successor.
        let dispose: DisposeFn = Arc::new({
            let owner = owner.clone();
            let verdicts = verdicts.clone();
            let ports = ports.clone();
            let child = child_session_id.to_owned();
            move || {
                let is_current = {
                    let mut held = owner.lock().expect("child guard owner poisoned");
                    let current = matches!(
                        held.installation.as_ref(),
                        Some(installation) if installation.id == installation_id
                    );
                    if current {
                        held.installation = None;
                    }
                    current
                };
                if !is_current {
                    return;
                }
                if let Some(dispose_verdicts) =
                    verdicts.dispose.lock().expect("verdicts poisoned").take()
                {
                    dispose_verdicts();
                }
                (ports.release_enforcement)(&child);
            }
        });
        owner
            .lock()
            .expect("child guard owner poisoned")
            .installation = Some(Installation {
            id: installation_id,
            guard,
            dispose: dispose.clone(),
        });
        Some(Box::new(move || dispose()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u049d::fork::read_only_fork_ceiling;
    use serde_json::json;

    fn ceiling() -> ForkCeiling {
        read_only_fork_ceiling()
    }

    fn request(paths: Option<Vec<String>>, no_file_effect: bool) -> ForkToolGuardRequest {
        ForkToolGuardRequest {
            child_session_id: "child".into(),
            tool: "read".into(),
            paths,
            no_file_effect,
            token: Some(7),
        }
    }

    #[test]
    fn an_uninstalled_ceiling_refuses_before_everything() {
        let decision = decide_fork_tool_use(
            None,
            &request(Some(vec![]), true),
            &|_, _| true,
            &|_, _, _| true,
        );
        assert!(matches!(
            decision,
            ForkToolDecision::Refused {
                code: ForkToolRefusal::CeilingUninstalled,
                ..
            }
        ));
    }

    #[test]
    fn a_tool_the_host_did_not_install_is_refused() {
        let decision = decide_fork_tool_use(
            Some(&ceiling()),
            &request(Some(vec![]), true),
            &|_, _| false,
            &|_, _, _| true,
        );
        match decision {
            ForkToolDecision::Refused { code, message } => {
                assert_eq!(code, ForkToolRefusal::ToolNotPermitted);
                assert_eq!(
                    message,
                    "a fork may not use read, which this host did not install"
                );
            }
            ForkToolDecision::Allowed => panic!("expected a refusal"),
        }
    }

    #[test]
    fn unknown_paths_are_refused() {
        let decision = decide_fork_tool_use(
            Some(&ceiling()),
            &request(None, false),
            &|_, _| true,
            &|_, _, _| true,
        );
        match decision {
            ForkToolDecision::Refused { code, message } => {
                assert_eq!(code, ForkToolRefusal::PathsUnknown);
                assert_eq!(
                    message,
                    "a fork may not run a tool whose paths could not be established"
                );
            }
            ForkToolDecision::Allowed => panic!("expected a refusal"),
        }
    }

    #[test]
    fn an_empty_path_set_requires_a_declared_no_file_effect() {
        let decision = decide_fork_tool_use(
            Some(&ceiling()),
            &request(Some(vec![]), false),
            &|_, _| true,
            &|_, _, _| true,
        );
        assert!(matches!(
            decision,
            ForkToolDecision::Refused {
                code: ForkToolRefusal::PathsUnknown,
                ..
            }
        ));
        let decision = decide_fork_tool_use(
            Some(&ceiling()),
            &request(Some(vec![]), true),
            &|_, _| true,
            &|_, _, _| true,
        );
        assert!(matches!(decision, ForkToolDecision::Allowed));
    }

    #[test]
    fn every_named_path_must_be_authorized_for_this_execution() {
        let decision = decide_fork_tool_use(
            Some(&ceiling()),
            &request(Some(vec!["/inside".into(), "/outside".into()]), false),
            &|_, _| true,
            &|_, path, token| path == "/inside" && token == Some(7),
        );
        match decision {
            ForkToolDecision::Refused { code, message } => {
                assert_eq!(code, ForkToolRefusal::PathOutsideWorkspace);
                assert_eq!(
                    message,
                    "a fork may only read inside the workspace it was granted"
                );
            }
            ForkToolDecision::Allowed => panic!("expected a refusal"),
        }
    }

    #[test]
    fn a_tool_the_ceiling_denies_never_reaches_the_path_check() {
        let mut request = request(Some(vec!["/inside".into()]), false);
        request.tool = "bash".into();
        let decision =
            decide_fork_tool_use(Some(&ceiling()), &request, &|_, _| true, &|_, _, _| true);
        assert!(matches!(
            decision,
            ForkToolDecision::Refused {
                code: ForkToolRefusal::ToolNotPermitted,
                ..
            }
        ));
    }

    fn ports(child: Option<String>, installed: bool) -> ForkToolGuardPorts {
        ForkToolGuardPorts {
            child_of: Box::new(move |_| child.clone()),
            enforcement_installed: Box::new(move |_| installed),
            tool_is_trusted: Box::new(|_, _| true),
            authorize_read_path: Box::new(|_, _, _| true),
        }
    }

    fn execution() -> ForkToolExecution {
        ForkToolExecution {
            name: "todo_write".into(),
            arguments: json!({}),
            agent: None,
            token: Some(3),
            turn: None,
        }
    }

    #[test]
    fn an_unattributed_execution_is_refused_as_child_unknown() {
        let guard = fork_tool_guard(
            Arc::new(ports(None, true)),
            |_| Some(ceiling()),
            |_| ForkToolDescription {
                paths: Some(vec![]),
                no_file_effect: true,
            },
        );
        let denial = guard(&execution()).expect("unattributed executions are refused");
        assert_eq!(denial.reason, "a fork may not act without a child session");
        assert_eq!(denial.info.name, "LiveshareForkDeniedError");
        assert_eq!(denial.info.code, "FORK_CHILD_UNKNOWN");
    }

    #[test]
    fn a_child_without_enforcement_fails_closed() {
        let guard = fork_tool_guard(
            Arc::new(ports(Some("child".into()), false)),
            |_| Some(ceiling()),
            |_| ForkToolDescription {
                paths: Some(vec![]),
                no_file_effect: true,
            },
        );
        let denial = guard(&execution()).expect("missing enforcement refuses");
        assert_eq!(
            denial.reason,
            "read-only execution limits are not installed for this fork"
        );
        assert_eq!(denial.info.code, "FORK_LIMITS_UNINSTALLED");
    }

    #[test]
    fn an_allowed_execution_passes_and_a_path_refusal_is_a_filesystem_denial() {
        let guard = fork_tool_guard(
            Arc::new(ports(Some("child".into()), true)),
            |_| Some(ceiling()),
            |_| ForkToolDescription {
                paths: Some(vec![]),
                no_file_effect: true,
            },
        );
        assert!(guard(&execution()).is_none());

        let mut outside = ports(Some("child".into()), true);
        outside.authorize_read_path = Box::new(|_, _, _| false);
        let guard = fork_tool_guard(
            Arc::new(outside),
            |_| Some(ceiling()),
            |_| ForkToolDescription {
                paths: Some(vec!["/outside".into()]),
                no_file_effect: false,
            },
        );
        let denial = guard(&execution()).expect("outside paths are refused");
        assert_eq!(denial.info.name, "FsError");
        assert_eq!(denial.info.code, "FS_SANDBOX_DENIED");
    }

    #[test]
    fn installation_lifecycle_fails_closed_and_replaces_atomically() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Clone, PartialEq, Eq, Hash)]
        struct TestContext(u64);

        let registered_guards = Arc::new(Mutex::new(Vec::<ChildGuard>::new()));
        let records = Arc::new(Mutex::new(Vec::<String>::new()));
        let releases = Arc::new(Mutex::new(Vec::<String>::new()));
        let verdict_sources = Arc::new(AtomicUsize::new(0));

        let ports = Arc::new(ChildEnforcementPorts::<TestContext> {
            context_of: Box::new(|child| {
                if child == "child" {
                    Some(TestContext(1))
                } else {
                    None
                }
            }),
            register_guard: Box::new({
                let registered = registered_guards.clone();
                move |_context, guard| {
                    registered.lock().unwrap().push(guard);
                    Some(Box::new(|| {}))
                }
            }),
            record_enforcement: Box::new({
                let records = records.clone();
                move |child, _ceiling| {
                    records.lock().unwrap().push(child.to_owned());
                    true
                }
            }),
            release_enforcement: Box::new({
                let releases = releases.clone();
                move |child| {
                    releases.lock().unwrap().push(child.to_owned());
                }
            }),
            register_verdict_source: Box::new({
                let verdict_sources = verdict_sources.clone();
                move |_context, _source| {
                    verdict_sources.fetch_add(1, Ordering::SeqCst);
                    Some(Box::new(|| {}))
                }
            }),
        });

        let installer = ChildEnforcementInstaller::<TestContext>::new();
        // An unknown child installs nothing.
        assert!(
            installer
                .install_child_enforcement(
                    "missing",
                    &ceiling(),
                    Arc::new(|_| None),
                    Box::new(|_| -> futures::future::BoxFuture<'static, ()> { Box::pin(async {}) }),
                    &ports,
                )
                .is_none()
        );

        let guard: ChildGuard = Arc::new(|_| None);
        let first = installer
            .install_child_enforcement(
                "child",
                &ceiling(),
                guard.clone(),
                Box::new(|_| -> futures::future::BoxFuture<'static, ()> { Box::pin(async {}) }),
                &ports,
            )
            .expect("the first installation succeeds");
        assert_eq!(registered_guards.lock().unwrap().len(), 1);
        assert_eq!(records.lock().unwrap().as_slice(), ["child"]);

        // The persistent guard delegates to the current installation.
        let persistent = registered_guards.lock().unwrap()[0].clone();
        assert!(persistent(&execution()).is_none());

        // Reinstallation registers no second persistent guard, and the obsolete disposer of the
        // first installation cannot release the successor.
        let second = installer
            .install_child_enforcement(
                "child",
                &ceiling(),
                guard,
                Box::new(|_| -> futures::future::BoxFuture<'static, ()> { Box::pin(async {}) }),
                &ports,
            )
            .expect("reinstallation succeeds");
        assert_eq!(registered_guards.lock().unwrap().len(), 1);
        assert_eq!(releases.lock().unwrap().as_slice(), ["child"]);
        first();
        assert_eq!(
            releases.lock().unwrap().as_slice(),
            ["child"],
            "the obsolete disposer must not release the successor"
        );
        assert!(persistent(&execution()).is_none());

        // Releasing the successor drops its record; the persistent guard then fails closed.
        second();
        assert_eq!(releases.lock().unwrap().as_slice(), ["child", "child"]);
        let denial = persistent(&execution()).expect("a released installation fails closed");
        assert_eq!(denial.info.code, "FORK_LIMITS_UNINSTALLED");
    }
}
