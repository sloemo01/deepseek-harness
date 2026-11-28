use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u045b::{
    CuaApplicationGrant, CuaApplicationId, CuaApplicationState, validate_application_id,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CuaAccessDecision {
    Allow,
    Deny,
    Ask,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaSessionDecision {
    pub identity: CuaApplicationGrant,
    pub decision: CuaAccessDecision,
    pub revision: u64,
}

/// One application's grants and revocation generations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaApplicationPermission {
    pub revoked: u64,
    pub always: Option<CuaApplicationGrant>,
    pub sessions: BTreeMap<String, CuaSessionDecision>,
}

/// Validated authoritative state; an empty migrated store never reimports legacy grants.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaPermissionState {
    pub migrated: bool,
    pub applications: BTreeMap<CuaApplicationId, CuaApplicationPermission>,
}

impl Default for CuaPermissionState {
    fn default() -> Self {
        Self {
            migrated: false,
            applications: BTreeMap::new(),
        }
    }
}

impl CuaPermissionState {
    pub fn validate(&self) -> Result<(), String> {
        for (id, app) in &self.applications {
            validate_application_id(id)?;
            if app
                .always
                .as_ref()
                .is_some_and(|identity| identity.id != *id)
            {
                return Err("Application identity does not match its stored key".into());
            }
            if app
                .sessions
                .values()
                .any(|session| session.identity.id != *id)
            {
                return Err("Application identity does not match its stored key".into());
            }
        }
        Ok(())
    }
}

/// Errors produced by consent and persistence operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuaPermissionError {
    pub code: &'static str,
    pub message: String,
}
impl std::fmt::Display for CuaPermissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for CuaPermissionError {}

fn error(code: &'static str, message: impl Into<String>) -> CuaPermissionError {
    CuaPermissionError {
        code,
        message: message.into(),
    }
}

/// Profile-scoped application consent. When `path` is absent the store is deliberately
/// process-local; when present every mutation is serialized through a mutex and written
/// atomically (`tmp` + rename) before the operation is visible as complete.
#[derive(Clone)]
pub struct CuaPermissionStore {
    inner: Arc<Mutex<CuaPermissionState>>,
    path: Option<PathBuf>,
}

impl CuaPermissionStore {
    pub fn memory(legacy: &[CuaApplicationGrant]) -> Result<Self, CuaPermissionError> {
        let mut state = CuaPermissionState::default();
        import_legacy(&mut state, legacy)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(state)),
            path: None,
        })
    }

    pub fn persistent(
        path: impl AsRef<Path>,
        legacy: &[CuaApplicationGrant],
    ) -> Result<Self, CuaPermissionError> {
        let path = path.as_ref().to_path_buf();
        let mut state = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<CuaPermissionState>(&text).map_err(|e| {
                error(
                    "PERMISSION_STORE_INVALID",
                    format!("Stored application permissions are invalid: {e}"),
                )
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => CuaPermissionState::default(),
            Err(e) => {
                return Err(error(
                    "PERMISSION_STORE_IO",
                    format!("Cannot read application permissions: {e}"),
                ));
            }
        };
        state
            .validate()
            .map_err(|m| error("PERMISSION_STORE_INVALID", m))?;
        if !state.migrated {
            import_legacy(&mut state, legacy)?;
            state.migrated = true;
        }
        let store = Self {
            inner: Arc::new(Mutex::new(state)),
            path: Some(path),
        };
        store.save()?;
        Ok(store)
    }

    pub fn persistent_available(&self) -> bool {
        self.path.is_some()
    }

    pub fn state(&self) -> CuaPermissionState {
        self.inner
            .lock()
            .expect("cua permission store poisoned")
            .clone()
    }

    fn save(&self) -> Result<(), CuaPermissionError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let state = self
            .inner
            .lock()
            .expect("cua permission store poisoned")
            .clone();
        state
            .validate()
            .map_err(|m| error("PERMISSION_STORE_INVALID", m))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                error(
                    "PERMISSION_STORE_IO",
                    format!("Cannot create permission directory: {e}"),
                )
            })?;
        }
        let text = serde_json::to_string_pretty(&state).map_err(|e| {
            error(
                "PERMISSION_STORE_IO",
                format!("Cannot encode application permissions: {e}"),
            )
        })?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, text).map_err(|e| {
            error(
                "PERMISSION_STORE_IO",
                format!("Cannot write application permissions: {e}"),
            )
        })?;
        fs::rename(&tmp, path).map_err(|e| {
            error(
                "PERMISSION_STORE_IO",
                format!("Cannot commit application permissions: {e}"),
            )
        })?;
        Ok(())
    }

    fn mutate(
        &self,
        id: &CuaApplicationId,
        mutate: impl FnOnce(&mut CuaApplicationPermission) -> Result<(), CuaPermissionError>,
    ) -> Result<(), CuaPermissionError> {
        validate_application_id(id).map_err(|m| error("INVALID_ARGUMENT", m))?;
        {
            let mut state = self.inner.lock().expect("cua permission store poisoned");
            let app = state.applications.entry(id.to_owned()).or_default();
            mutate(app)?;
        }
        self.save()
    }

    /// Project application decisions without requesting native permissions.
    pub fn status(&self) -> CuaApplicationState {
        let state = self.state();
        let mut allowed_apps = Vec::new();
        let mut blocked_apps = Vec::new();
        for app in state.applications.values() {
            if let Some(always) = &app.always {
                allowed_apps.push(always.clone());
            } else if let Some(denied) = app
                .sessions
                .values()
                .find(|session| session.decision == CuaAccessDecision::Deny)
            {
                blocked_apps.push(denied.identity.clone());
            }
        }
        CuaApplicationState {
            allowed_apps,
            blocked_apps,
            persistent_available: self.persistent_available(),
        }
    }

    /// Read the live consent generation for one session/application pair.
    pub fn observe(&self, id: &str, session_id: &str) -> (u64, Option<CuaSessionDecision>, bool) {
        let state = self.state();
        let app = state.applications.get(id);
        (
            app.map(|a| a.revoked).unwrap_or(0),
            app.and_then(|a| a.sessions.get(session_id).cloned()),
            app.is_some_and(|a| a.always.is_some()),
        )
    }

    /// Persist a session or persistent allowance. Revision increments exactly once for
    /// a changed session decision; rewriting the same allowance is generation-stable.
    pub fn allow(
        &self,
        session_id: &str,
        identity: CuaApplicationGrant,
        persistent: bool,
    ) -> Result<(u64, u64), CuaPermissionError> {
        validate_application_id(&identity.id).map_err(|m| error("INVALID_ARGUMENT", m))?;
        if persistent && !self.persistent_available() {
            return Err(error(
                "APP_ACCESS_DENIED",
                "Application permissions cannot be saved in this composition",
            ));
        }
        let mut result = (0, 0);
        let id = identity.id.clone();
        self.mutate(&id, |app| {
            let previous = app.sessions.get(session_id).cloned();
            let revision = if previous
                .as_ref()
                .is_some_and(|p| p.decision == CuaAccessDecision::Allow)
                && (persistent || app.always.is_some())
            {
                previous.as_ref().map(|p| p.revision).unwrap_or(0)
            } else {
                previous.as_ref().map(|p| p.revision + 1).unwrap_or(1)
            };
            if persistent {
                app.always = Some(identity.clone());
            }
            app.sessions.insert(
                session_id.to_owned(),
                CuaSessionDecision {
                    identity,
                    decision: CuaAccessDecision::Allow,
                    revision,
                },
            );
            result = (app.revoked, revision);
            Ok(())
        })?;
        Ok(result)
    }

    /// Persist refusal. Refusals from any session block future free-text selection until retryApproval.
    pub fn deny(
        &self,
        session_id: &str,
        identity: CuaApplicationGrant,
    ) -> Result<u64, CuaPermissionError> {
        let mut revision = 0;
        let id = identity.id.clone();
        self.mutate(&id, |app| {
            let previous = app.sessions.get(session_id);
            revision = previous.map(|p| p.revision + 1).unwrap_or(1);
            app.sessions.insert(
                session_id.to_owned(),
                CuaSessionDecision {
                    identity,
                    decision: CuaAccessDecision::Deny,
                    revision,
                },
            );
            Ok(())
        })?;
        Ok(revision)
    }

    /// Remove saved and session consent. Every session decision becomes deny with an
    /// incremented revision and the whole application's revocation generation advances.
    pub fn revoke(&self, id: &CuaApplicationId) -> Result<(), CuaPermissionError> {
        self.mutate(id, |app| {
            app.revoked += 1;
            for session in app.sessions.values_mut() {
                session.decision = CuaAccessDecision::Deny;
                session.revision += 1;
            }
            Ok(())
        })
    }

    /// Clear refusals without granting access or restoring old handles.
    pub fn retry_approval(&self, id: &CuaApplicationId) -> Result<(), CuaPermissionError> {
        self.mutate(id, |app| {
            if app
                .sessions
                .values()
                .any(|session| session.decision == CuaAccessDecision::Deny)
            {
                for session in app.sessions.values_mut() {
                    if session.decision == CuaAccessDecision::Deny {
                        session.decision = CuaAccessDecision::Ask;
                        session.revision += 1;
                    }
                }
            }
            Ok(())
        })
    }

    /// Check that a captured grant generation is still valid at the operation that dispatches native work.
    pub fn is_authorized(&self, id: &str, session_id: &str, revoked: u64, revision: u64) -> bool {
        let state = self.state();
        let Some(app) = state.applications.get(id) else {
            return false;
        };
        if app.revoked != revoked {
            return false;
        }
        if app.always.is_some() {
            return true;
        }
        app.sessions.get(session_id).is_some_and(|session| {
            session.decision == CuaAccessDecision::Allow && session.revision == revision
        })
    }
}

fn import_legacy(
    state: &mut CuaPermissionState,
    legacy: &[CuaApplicationGrant],
) -> Result<(), CuaPermissionError> {
    for grant in legacy {
        validate_application_id(&grant.id).map_err(|m| error("INVALID_ARGUMENT", m))?;
        let app = state.applications.entry(grant.id.clone()).or_default();
        app.always = Some(grant.clone());
    }
    state.migrated = true;
    Ok(())
}

/// Input owned by one program/turn. Explicit downs persist across programs and turns;
/// failure, cancellation, connection closure and disposal release owned input in reverse
/// dispatch order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CuaHeldInputs {
    keys: Vec<String>,
    buttons: Vec<String>,
}

impl CuaHeldInputs {
    pub fn press_key(&mut self, key: impl Into<String>) {
        self.keys.push(key.into());
    }
    pub fn release_key(&mut self, key: &str) -> bool {
        if let Some(index) = self.keys.iter().rposition(|held| held == key) {
            self.keys.remove(index);
            true
        } else {
            false
        }
    }
    pub fn press_button(&mut self, button: impl Into<String>) {
        self.buttons.push(button.into());
    }
    pub fn release_button(&mut self, button: &str) -> bool {
        if let Some(index) = self.buttons.iter().rposition(|held| held == button) {
            self.buttons.remove(index);
            true
        } else {
            false
        }
    }
    /// Reverse-dispatch-order release plan: keys and buttons are interleaved in the
    /// native implementation. This compact representation exposes both groups in the
    /// same reverse priority used by cleanup while preserving each group's order.
    pub fn release_plan(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for key in self.keys.iter().rev() {
            out.push(("key".into(), key.clone()));
        }
        for button in self.buttons.iter().rev() {
            out.push(("mouse".into(), button.clone()));
        }
        out
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.buttons.is_empty()
    }
}
