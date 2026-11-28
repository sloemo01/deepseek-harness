//! Test-owned workspaces face: observable list plus recorded actions.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::core::{AbortSignal, SnapshotStore};
use super::fixtures::{
    BoxFuture, Stabilizer, WorkspaceSnapshot, WorkspaceView, immediate_stabilizer,
    workspace_snapshot,
};

/// Calls observed on the action face, newest last.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceCall {
    pub method: &'static str,
    pub args: Vec<Value>,
}

/// Replaceable action implementation. The recorded call is appended before it runs.
pub type WorkspaceStub =
    Arc<dyn Fn(Vec<Value>) -> BoxFuture<'static, Result<Value, String>> + Send + Sync + 'static>;

struct Inner {
    list: SnapshotStore<WorkspaceSnapshot>,
    calls: Mutex<Vec<WorkspaceCall>>,
    stubs: Mutex<HashMap<&'static str, WorkspaceStub>>,
    stabilizer: Stabilizer,
}

/// Workspaces test double implementing the controller action face with inert
/// echo defaults. Feature tests replace richer behavior through [`TestWorkspaces::stub`].
#[derive(Clone)]
pub struct TestWorkspaces {
    inner: Arc<Inner>,
}

impl TestWorkspaces {
    pub fn new(stabilizer: Stabilizer) -> Self {
        Self {
            inner: Arc::new(Inner {
                list: SnapshotStore::new(workspace_snapshot()),
                calls: Mutex::new(Vec::new()),
                stubs: Mutex::new(HashMap::new()),
                stabilizer,
            }),
        }
    }

    /// The `useWorkspaces` standard feed.
    pub fn list(&self) -> SnapshotStore<WorkspaceSnapshot> {
        self.inner.list.clone()
    }

    pub fn calls(&self) -> Vec<WorkspaceCall> {
        self.inner
            .calls
            .lock()
            .expect("workspace calls poisoned")
            .clone()
    }

    fn stabilize(&self, mutation: impl FnOnce()) {
        let mut mutation = Some(mutation);
        let mut wrapped = move || {
            if let Some(mutation) = mutation.take() {
                mutation();
            }
        };
        (self.inner.stabilizer)(&mut wrapped);
    }

    /// Update the workspace list state through a draft mutator.
    pub async fn update(&self, mutate: impl FnOnce(&mut WorkspaceSnapshot)) {
        let list = self.inner.list.clone();
        self.stabilize(move || {
            list.update(mutate);
        });
    }

    /// Replace an action's behavior (the recorded call is still appended first).
    pub fn stub(&self, method: &'static str, implementation: WorkspaceStub) {
        self.inner
            .stubs
            .lock()
            .expect("workspace stubs poisoned")
            .insert(method, implementation);
    }

    fn record(&self, method: &'static str, args: Vec<Value>) {
        self.inner
            .calls
            .lock()
            .expect("workspace calls poisoned")
            .push(WorkspaceCall { method, args });
    }

    fn stub_for(&self, method: &'static str) -> Option<WorkspaceStub> {
        self.inner
            .stubs
            .lock()
            .expect("workspace stubs poisoned")
            .get(method)
            .cloned()
    }

    /// Create a Workspace (recorded). The default echoes a view derived from the input.
    pub async fn create(&self, input: Value) -> Result<WorkspaceView, String> {
        let args = vec![input.clone()];
        self.record("create", args.clone());
        if let Some(stub) = self.stub_for("create") {
            let value = stub(args).await?;
            return workspace_view_from_value(value);
        }
        let path = input.get("path").and_then(Value::as_str).unwrap_or("");
        Ok(WorkspaceView::new(format!("ws-{path}"), path, path))
    }

    /// Initialize the default Workspace; default is an ineligible first use (`None`).
    pub async fn initialize_default(
        &self,
        signal: Option<AbortSignal>,
    ) -> Result<Option<WorkspaceView>, String> {
        let signal_value = signal
            .as_ref()
            .map(|signal| json!({ "aborted": signal.aborted() }));
        let args = vec![signal_value.unwrap_or(Value::Null)];
        self.record("initializeDefault", args.clone());
        if let Some(stub) = self.stub_for("initializeDefault") {
            return match stub(args).await? {
                Value::Null => Ok(None),
                value => workspace_view_from_value(value).map(Some),
            };
        }
        Ok(None)
    }

    /// Rename a Workspace (recorded). The default echoes a minimal view.
    pub async fn rename(&self, workspace_id: &str, title: &str) -> Result<WorkspaceView, String> {
        let args = vec![json!(workspace_id), json!(title)];
        self.record("rename", args.clone());
        if let Some(stub) = self.stub_for("rename") {
            return workspace_view_from_value(stub(args).await?);
        }
        Ok(WorkspaceView::new(workspace_id, title, format!("/{title}")))
    }

    /// Delete a Workspace (recorded; default no-op).
    pub async fn delete(&self, workspace_id: &str) -> Result<(), String> {
        let args = vec![json!(workspace_id)];
        self.record("delete", args.clone());
        if let Some(stub) = self.stub_for("delete") {
            stub(args).await?;
        }
        Ok(())
    }

    /// Move a Workspace in display order (recorded; default no-op).
    pub async fn insert_before(
        &self,
        workspace_id: &str,
        before_workspace_id: Option<&str>,
    ) -> Result<(), String> {
        let args = vec![
            json!(workspace_id),
            before_workspace_id.map_or(Value::Null, |id| json!(id)),
        ];
        self.record("insertBefore", args.clone());
        if let Some(stub) = self.stub_for("insertBefore") {
            stub(args).await?;
        }
        Ok(())
    }

    /// Move an accounted session (recorded). The default echoes a minimal view.
    pub async fn insert_session_before(
        &self,
        workspace_id: &str,
        session_id: &str,
        before_session_id: Option<&str>,
    ) -> Result<WorkspaceView, String> {
        let args = vec![
            json!(workspace_id),
            json!(session_id),
            before_session_id.map_or(Value::Null, |id| json!(id)),
        ];
        self.record("insertSessionBefore", args.clone());
        if let Some(stub) = self.stub_for("insertSessionBefore") {
            return workspace_view_from_value(stub(args).await?);
        }
        let mut view = WorkspaceView::new(workspace_id, "", "");
        view.session_ids = vec![session_id.to_string()];
        Ok(view)
    }

    /// Archive a session. The default mirrors the production face's observable effect.
    pub async fn archive_session(&self, session_id: &str) -> Result<(), String> {
        let args = vec![json!(session_id)];
        self.record("archiveSession", args.clone());
        if let Some(stub) = self.stub_for("archiveSession") {
            stub(args).await?;
            return Ok(());
        }
        let session_id = session_id.to_string();
        self.update(move |draft| {
            draft.archived_session_ids.push(session_id);
        })
        .await;
        Ok(())
    }

    /// Unarchive a session. The default removes the id from the archive set.
    pub async fn unarchive_session(&self, session_id: &str) -> Result<(), String> {
        let args = vec![json!(session_id)];
        self.record("unarchiveSession", args.clone());
        if let Some(stub) = self.stub_for("unarchiveSession") {
            stub(args).await?;
            return Ok(());
        }
        let session_id = session_id.to_string();
        self.update(move |draft| {
            draft.archived_session_ids.retain(|id| id != &session_id);
        })
        .await;
        Ok(())
    }

    /// Pin a session. The default makes the id lead the pin set.
    pub async fn pin_session(&self, session_id: &str) -> Result<(), String> {
        let args = vec![json!(session_id)];
        self.record("pinSession", args.clone());
        if let Some(stub) = self.stub_for("pinSession") {
            stub(args).await?;
            return Ok(());
        }
        let session_id = session_id.to_string();
        self.update(move |draft| {
            draft.pinned_session_ids.retain(|id| id != &session_id);
            draft.pinned_session_ids.insert(0, session_id);
        })
        .await;
        Ok(())
    }

    /// Unpin a session. The default removes the id from the pin set.
    pub async fn unpin_session(&self, session_id: &str) -> Result<(), String> {
        let args = vec![json!(session_id)];
        self.record("unpinSession", args.clone());
        if let Some(stub) = self.stub_for("unpinSession") {
            stub(args).await?;
            return Ok(());
        }
        let session_id = session_id.to_string();
        self.update(move |draft| {
            draft.pinned_session_ids.retain(|id| id != &session_id);
        })
        .await;
        Ok(())
    }
}

impl Default for TestWorkspaces {
    fn default() -> Self {
        Self::new(immediate_stabilizer())
    }
}

fn workspace_view_from_value(value: Value) -> Result<WorkspaceView, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "workspace stub must resolve to a Workspace view object".to_string())?;
    let workspace_id = object
        .get("workspaceId")
        .or_else(|| object.get("workspace_id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let path = object
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let session_ids = object
        .get("sessionIds")
        .or_else(|| object.get("session_ids"))
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let extra = object
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "workspaceId" | "workspace_id" | "title" | "path" | "sessionIds" | "session_ids"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Ok(WorkspaceView {
        workspace_id,
        title,
        path,
        session_ids,
        extra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pin_archive_and_unpin_mirror_observable_effects() {
        let workspaces = TestWorkspaces::default();
        workspaces.pin_session("s1").await.unwrap();
        workspaces.pin_session("s2").await.unwrap();
        workspaces.archive_session("s1").await.unwrap();
        assert_eq!(
            workspaces.list().get_snapshot().pinned_session_ids,
            ["s2", "s1"]
        );
        assert_eq!(
            workspaces.list().get_snapshot().archived_session_ids,
            ["s1"]
        );
        workspaces.unpin_session("s2").await.unwrap();
        workspaces.unarchive_session("s1").await.unwrap();
        assert_eq!(workspaces.list().get_snapshot().pinned_session_ids, ["s1"]);
        assert!(
            workspaces
                .list()
                .get_snapshot()
                .archived_session_ids
                .is_empty()
        );
        assert_eq!(
            workspaces
                .calls()
                .iter()
                .map(|call| call.method)
                .collect::<Vec<_>>(),
            [
                "pinSession",
                "pinSession",
                "archiveSession",
                "unpinSession",
                "unarchiveSession"
            ]
        );
    }
}
