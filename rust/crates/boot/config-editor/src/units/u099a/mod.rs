//! Profile configuration edits using raw Cordis YAML and transactional reconciliation.

use dsh_boot_hmr::units::u100a::{HMR_SERVICE, Hmr};
use dsh_cordis::{Context as CordisContext, Plugin, js_bridge::stringify_entry_yaml};
use dsh_prelude::{
    anyhow::{Context, Result, anyhow, ensure},
    async_trait,
    serde_json::{Map, Value, json},
    tokio::{self, sync::Mutex},
};
use dsh_util_atomic_write::units::u077b::{
    FileLockOptions, WithFileLockError, WriteFileAtomicOptions, with_file_lock, write_file_atomic,
};
use dsh_vendor_include::units::u102a::{ComposedEntries, compose, parse_patch};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};
use yaml_edit::{Document, Mapping, YamlFile, YamlNode};

pub type Config = Map<String, Value>;
pub const SERVICE: &str = "configEditor";

/// Holds the bundle and overlay layers surrounding the editable profile patch.
pub struct ProfileLayers {
    pub bundle_patches: Vec<Value>,
    pub home_and_command_line_patches: Vec<Value>,
}

/// An addressable Loader row identity. Replacing its live fiber changes the revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub revision: u64,
}

pub struct Configuration {
    pub entry: Entry,
    pub inherited: Config,
    pub r#override: Config,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("Configuration entry is no longer available")]
    Unavailable,
    #[error("Configuration entry changed during reload")]
    Replaced,
    #[error("Configuration for {0:?} is overridden by a home patch or command-line overlay")]
    Masked(String),
}

/// Implemented by the live profile owner. Reconciliation runs under the editor's exclusive gate.
#[async_trait]
pub trait LiveProfile: Send + Sync {
    fn layers(&self) -> Result<ProfileLayers>;
    fn entries(&self) -> Vec<Entry>;
    /// Return the entry's current raw configuration after reconciliation.
    fn current_config(&self, entry: &Entry) -> Result<Config>;
    /// Validate `config` against the entry's active fiber, rejecting an inactive fiber first.
    async fn validate(&self, entry: &Entry, config: &Config) -> Result<()>;
    async fn reconcile(&self, tree: ComposedEntries, required: Option<&str>) -> Result<()>;
}

#[derive(Clone)]
pub struct Editor {
    document: PathBuf,
    profile: Arc<dyn LiveProfile>,
    gate: Gate,
}

#[derive(Clone)]
enum Gate {
    Local(Arc<Mutex<()>>),
    Hmr(Arc<Hmr>),
}

impl Editor {
    pub fn new(document: PathBuf, profile: Arc<dyn LiveProfile>, gate: Arc<Mutex<()>>) -> Self {
        Self {
            document,
            profile,
            gate: Gate::Local(gate),
        }
    }

    pub fn with_hmr(document: PathBuf, profile: Arc<dyn LiveProfile>, hmr: Arc<Hmr>) -> Self {
        Self {
            document,
            profile,
            gate: Gate::Hmr(hmr),
        }
    }

    pub fn document_path(&self) -> &Path {
        &self.document
    }

    /// Return live, uniquely addressable profile entries.
    pub fn entries(&self) -> Vec<Entry> {
        let entries = self.profile.entries();
        entries
            .iter()
            .filter(|entry| unique_entry(&entries, entry))
            .cloned()
            .collect()
    }

    pub fn configuration(&self) -> Result<Vec<Configuration>> {
        let contents = read(&self.document)?;
        let patches = parse_patch(&contents, &self.document)?;
        let layers = self.profile.layers()?;
        let entries = self.entries();
        let overridden: HashSet<&str> = patches
            .iter()
            .filter(|row| {
                row.get("insert").is_none()
                    && row
                        .as_object()
                        .is_some_and(|row| row.contains_key("config"))
            })
            .filter_map(|row| row["id"].as_str())
            .collect();
        let composed = if entries
            .iter()
            .any(|entry| !overridden.contains(entry.id.as_str()))
        {
            let tree = compose(
                Vec::new(),
                layers.bundle_patches.iter().chain(&patches).cloned(),
                |_, _| {},
            )?;
            flatten(&tree.entries)
        } else {
            Vec::new()
        };
        entries
            .iter()
            .map(|entry| {
                let inherited = if overridden.contains(entry.id.as_str()) {
                    inherited_config(&layers, &patches, entry)?
                } else {
                    composed
                        .iter()
                        .find(|row| row["id"] == entry.id)
                        .map(config)
                        .unwrap_or_default()
                };
                let profile_override = patches
                    .iter()
                    .rev()
                    .find(|row| row["id"] == entry.id && row.get("config").is_some())
                    .map(config)
                    .unwrap_or_default();
                Ok(Configuration {
                    entry: entry.clone(),
                    inherited,
                    r#override: profile_override,
                })
            })
            .collect()
    }

    /// Apply a whole-config edit. Return an error if a higher layer masks the change.
    pub async fn edit(
        &self,
        entry: &Entry,
        change: impl FnOnce(Config, Config) -> Result<Config> + Send + 'static,
    ) -> Result<()> {
        let editor = self.clone();
        let entry = entry.clone();
        match &self.gate {
            Gate::Local(gate) => {
                let gate = gate.clone().lock_owned().await;
                tokio::spawn(async move {
                    let _gate = gate;
                    editor.apply_edit(&entry, change).await
                })
                .await?
            }
            Gate::Hmr(hmr) => {
                hmr.check_transaction_entry()?;
                let hmr = hmr.clone();
                tokio::spawn(
                    async move { hmr.run_exclusive(editor.apply_edit(&entry, change)).await },
                )
                .await?
            }
        }
    }

    async fn apply_edit(
        &self,
        entry: &Entry,
        change: impl FnOnce(Config, Config) -> Result<Config> + Send,
    ) -> Result<()> {
        let directory = self
            .document
            .parent()
            .ok_or_else(|| anyhow!("profile patch has no parent directory"))?;
        let lock_target = directory.join("package.json");
        with_file_lock(
            lock_target,
            || self.apply_edit_locked(entry, change),
            FileLockOptions::default(),
        )
        .await
        .map_err(|error| match error {
            WithFileLockError::Operation(error) => error,
            error => anyhow!(error.to_string()),
        })?;
        Ok(())
    }

    async fn apply_edit_locked(
        &self,
        entry: &Entry,
        change: impl FnOnce(Config, Config) -> Result<Config> + Send,
    ) -> Result<()> {
        ensure!(
            unique_entry(&self.profile.entries(), entry),
            EditError::Unavailable
        );
        let initial = read(&self.document)?;
        let before_patches = parse_patch(&initial, &self.document)?;
        let before_layers = self.profile.layers()?;
        let before_tree = effective_tree(&before_layers, &before_patches)?;
        self.profile.reconcile(before_tree, None).await?;
        ensure!(
            unique_entry(&self.profile.entries(), entry),
            EditError::Replaced
        );
        let current = self.profile.current_config(entry)?;
        let reloaded = read(&self.document)?;
        let reloaded_patches = parse_patch(&reloaded, &self.document)?;
        let inherited = inherited_config(&self.profile.layers()?, &reloaded_patches, entry)?;
        let next = change(current, inherited.clone())?;
        self.profile.validate(entry, &next).await?;
        let before = read(&self.document)?;
        let after = edit_document(&before, entry, &next, next == inherited)?;
        let after_layers = self.profile.layers()?;
        let after_tree = effective_tree(&after_layers, &parse_patch(&after, &self.document)?)?;
        ensure!(
            entry_config(&after_tree, entry)? == next,
            EditError::Masked(entry.id.clone())
        );
        persist(&self.document, &after).await?;
        if let Err(error) = self.profile.reconcile(after_tree, Some(&entry.id)).await {
            persist(&self.document, &before).await?;
            self.profile
                .reconcile(effective_tree(&before_layers, &before_patches)?, None)
                .await?;
            return Err(error);
        }
        Ok(())
    }
}

pub struct ConfigEditorPlugin {
    pub document: PathBuf,
    pub profile: Arc<dyn LiveProfile>,
    pub gate: Arc<Mutex<()>>,
}

#[async_trait]
impl Plugin for ConfigEditorPlugin {
    fn name(&self) -> &'static str {
        "config-editor"
    }

    async fn apply(&self, ctx: &CordisContext) -> Result<()> {
        let editor = if let Some(hmr) = ctx.get::<Hmr>(HMR_SERVICE) {
            Editor::with_hmr(self.document.clone(), self.profile.clone(), hmr)
        } else {
            Editor::new(
                self.document.clone(),
                self.profile.clone(),
                self.gate.clone(),
            )
        };
        ctx.provide(SERVICE, Arc::new(editor))?;
        Ok(())
    }
}

fn read(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(contents) => Ok(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("[]\n".into()),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

async fn persist(path: &Path, contents: &str) -> Result<()> {
    write_file_atomic(
        path,
        contents,
        WriteFileAtomicOptions {
            mode: 0o600,
            dir_mode: None,
        },
    )
    .await
    .with_context(|| format!("replace {}", path.display()))
}

fn unique_entry(entries: &[Entry], entry: &Entry) -> bool {
    let mut matches = entries.iter().filter(|candidate| candidate.id == entry.id);
    matches.next() == Some(entry) && matches.next().is_none()
}

fn config(row: &Value) -> Config {
    row["config"].as_object().cloned().unwrap_or_default()
}

/// Flatten group-owned rows after their containing row, matching the Loader oracle.
pub fn flatten(rows: &[Value]) -> Vec<Value> {
    flattened(rows).into_iter().cloned().collect()
}

fn flattened(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .flat_map(|row| {
            let mut rows = vec![row];
            if row["group"].as_bool().unwrap_or(false)
                && let Some(children) = row["config"].as_array()
            {
                rows.extend(flattened(children));
            }
            rows
        })
        .collect()
}

fn entry_config(tree: &ComposedEntries, entry: &Entry) -> Result<Config> {
    flattened(&tree.entries)
        .into_iter()
        .find(|row| row["id"] == entry.id)
        .map(config)
        .ok_or_else(|| anyhow!("Configuration entry {:?} is no longer available", entry.id))
}

fn effective_tree(layers: &ProfileLayers, profile: &[Value]) -> Result<ComposedEntries> {
    compose(
        Vec::new(),
        layers
            .bundle_patches
            .iter()
            .chain(profile)
            .chain(&layers.home_and_command_line_patches)
            .cloned(),
        |_, _| {},
    )
}

fn inherited_config(layers: &ProfileLayers, profile: &[Value], entry: &Entry) -> Result<Config> {
    let patches = layers
        .bundle_patches
        .iter()
        .cloned()
        .chain(profile.iter().cloned().map(|mut row| {
            if row["id"] == entry.id && row.get("insert").is_none() {
                row.as_object_mut()
                    .expect("validated patch row")
                    .remove("config");
            }
            row
        }));
    let tree = compose(Vec::new(), patches, |_, _| {})?;
    Ok(flattened(&tree.entries)
        .into_iter()
        .find(|row| row["id"] == entry.id)
        .map(config)
        .unwrap_or_default())
}

fn mapping(value: &Value) -> Result<Mapping> {
    Document::from_str(&stringify_entry_yaml(value))
        .context("build YAML config node")?
        .as_mapping()
        .ok_or_else(|| anyhow!("configuration must be a YAML mapping"))
}

fn raw_string(row: &Mapping, key: &str) -> Option<String> {
    row.get(key)?.as_scalar().map(|scalar| scalar.as_string())
}

fn flow_item_range(node: &YamlNode) -> Option<yaml_edit::TextPosition> {
    match node {
        YamlNode::Scalar(node) => Some(node.byte_range()),
        YamlNode::Mapping(node) => Some(node.byte_range()),
        YamlNode::Sequence(node) => Some(node.byte_range()),
        YamlNode::Alias(_) | YamlNode::TaggedNode(_) => None,
    }
}

/// Render a one-line flow root as a block source before editing. The YAML
/// oracle always writes the profile patch root in block style, while existing
/// rows keep their own flow or block node style.
fn flow_root_as_block_source(before: &str, rows: &yaml_edit::Sequence) -> Option<(String, bool)> {
    let root = rows.byte_range();
    let root_text = before.get(root.start as usize..root.end as usize)?;
    if root_text.contains(['\n', '\r', '#']) {
        return None;
    }
    let mut items = Vec::new();
    for index in 0..rows.len() {
        let range = flow_item_range(&rows.get(index)?)?;
        let text = before.get(range.start as usize..range.end as usize)?.trim();
        items.push(format!("- {text}"));
    }
    let placeholder = items.is_empty();
    if placeholder {
        items.push("- __dsh_config_editor_block_placeholder: null".into());
    }
    let mut converted = String::with_capacity(before.len() + items.join("\n").len());
    converted.push_str(&before[..root.start as usize]);
    converted.push_str(&items.join("\n"));
    converted.push_str(&before[root.end as usize..]);
    Some((converted, placeholder))
}

fn finish_document(yaml: &YamlFile) -> String {
    let mut output = yaml.to_string();
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output
}

fn edit_document(before: &str, entry: &Entry, next: &Config, reset: bool) -> Result<String> {
    edit_document_impl(before, entry, next, reset, false)
}

fn edit_document_impl(
    before: &str,
    entry: &Entry,
    next: &Config,
    reset: bool,
    remove_placeholder: bool,
) -> Result<String> {
    let yaml = YamlFile::from_str(before).context("parse profile patch for editing")?;
    let rows = yaml
        .document()
        .and_then(|doc| doc.as_sequence())
        .ok_or_else(|| anyhow!("Profile patch must be a YAML sequence"))?;
    if rows.is_flow_style()
        && !remove_placeholder
        && let Some((converted, placeholder)) = flow_root_as_block_source(before, &rows)
    {
        return edit_document_impl(&converted, entry, next, reset, placeholder);
    }
    if remove_placeholder {
        rows.remove(0);
    }
    for index in (0..rows.len()).rev() {
        let Some(row) = rows.get(index) else {
            continue;
        };
        let Some(row) = row.as_mapping() else {
            continue;
        };
        if row.contains_key("insert") || raw_string(row, "id").as_deref() != Some(entry.id.as_str())
        {
            continue;
        }
        if reset {
            row.remove("config");
            let identity_fields = 1 + usize::from(row.contains_key("name"));
            if row.len() == identity_fields {
                rows.remove(index);
            }
        } else if raw_string(row, "name").is_none_or(|name| name == entry.name) {
            row.set("config", mapping(&Value::Object(next.clone()))?);
            return Ok(finish_document(&yaml));
        }
    }
    if !reset {
        rows.push(mapping(
            &json!({"id": entry.id, "name": entry.name, "config": next}),
        )?);
    }
    Ok(finish_document(&yaml))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn preserves_unrelated_yaml_comments_and_expression_tags() {
        let before = "# owned by deployment\n- id: other\n  disabled: !!js 'false'\n";
        let target = Entry {
            id: "agent".into(),
            name: "provider".into(),
            revision: 3,
        };
        let config = json!({"nested":{"__jsExpr":"ctx.value"}})
            .as_object()
            .unwrap()
            .clone();
        let after = edit_document(before, &target, &config, false).unwrap();
        assert!(after.starts_with(before));
        let patches = parse_patch(&after, Path::new("/profile/cordis.patch.yml")).unwrap();
        assert_eq!(patches[1]["config"], Value::Object(config.clone()));
        let reset = edit_document(&after, &target, &config, true).unwrap();
        assert_eq!(
            parse_patch(&reset, Path::new("/profile/cordis.patch.yml")).unwrap(),
            patches[..1]
        );
        assert!(reset.starts_with("# owned by deployment\n"));
    }

    #[test]
    fn flow_profile_roots_are_written_as_block_sequences() {
        let target = Entry {
            id: "agent".into(),
            name: "provider".into(),
            revision: 0,
        };
        let config = json!({"enabled": true}).as_object().unwrap().clone();
        let empty = edit_document("[]\n", &target, &config, false).unwrap();
        assert_eq!(
            empty,
            "- id: agent\n  name: provider\n  config:\n    enabled: true\n"
        );

        let before = "[{\"id\":\"other\",\"disabled\":false}]\n";
        let after = edit_document(before, &target, &config, false).unwrap();
        assert!(after.starts_with("- "));
        assert!(!after.starts_with('['));
        assert!(after.contains("- id: agent\n  name: provider\n  config:\n"));
        let patches = parse_patch(&after, Path::new("/profile/cordis.patch.yml")).unwrap();
        assert_eq!(patches[0]["id"], "other");
        assert_eq!(patches[1]["config"], Value::Object(config));
    }

    struct ConfigurationProfile {
        entries: Vec<Entry>,
    }

    #[async_trait]
    impl LiveProfile for ConfigurationProfile {
        fn layers(&self) -> Result<ProfileLayers> {
            Ok(ProfileLayers {
                bundle_patches: vec![json!({"insert": [
                    {"id":"first","name":"probe","config":{"ordinary":"fixed","token":"private"}},
                    {"id":"second","name":"probe","config":{"ordinary":"second"}}
                ]})],
                home_and_command_line_patches: Vec::new(),
            })
        }

        fn entries(&self) -> Vec<Entry> {
            self.entries.clone()
        }

        fn current_config(&self, _entry: &Entry) -> Result<Config> {
            unreachable!("configuration reads do not inspect live configs")
        }

        async fn validate(&self, _entry: &Entry, _config: &Config) -> Result<()> {
            unreachable!("configuration reads do not validate")
        }

        async fn reconcile(&self, _tree: ComposedEntries, _required: Option<&str>) -> Result<()> {
            unreachable!("configuration reads do not reconcile")
        }
    }

    #[test]
    fn configuration_detaches_inheritance_and_uses_the_last_raw_config_row() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cordis.patch.yml");
        fs::write(
            &path,
            "- id: first\n  name: wrong-name\n  config:\n    count: 8\n- id: first\n  config:\n    count: 9\n- id: first\n  insert: []\n  config:\n    count: 10\n",
        )
        .unwrap();
        let first = Entry {
            id: "first".into(),
            name: "probe".into(),
            revision: 0,
        };
        let second = Entry {
            id: "second".into(),
            name: "probe".into(),
            revision: 0,
        };
        let profile = Arc::new(ConfigurationProfile {
            entries: vec![first.clone(), first.clone(), second.clone()],
        });
        let editor = Editor::new(path, profile, Arc::new(Mutex::new(())));
        assert_eq!(editor.entries(), vec![second.clone()]);
        let rows = editor.configuration().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].inherited,
            json!({"ordinary":"second"}).as_object().unwrap().clone()
        );
        assert!(rows[0].r#override.is_empty());

        let profile = Arc::new(ConfigurationProfile {
            entries: vec![first.clone()],
        });
        let editor = Editor::new(
            directory.path().join("cordis.patch.yml"),
            profile,
            Arc::new(Mutex::new(())),
        );
        let rows = editor.configuration().unwrap();
        assert_eq!(rows[0].entry, first);
        assert_eq!(
            rows[0].inherited,
            json!({"ordinary":"fixed","token":"private"})
                .as_object()
                .unwrap()
                .clone()
        );
        assert_eq!(
            rows[0].r#override,
            json!({"count":10}).as_object().unwrap().clone()
        );
    }

    struct Profile {
        document: PathBuf,
        entry: Entry,
        attempts: AtomicUsize,
    }

    #[async_trait]
    impl LiveProfile for Profile {
        fn layers(&self) -> Result<ProfileLayers> {
            Ok(ProfileLayers {
                bundle_patches: vec![json!({
                    "insert": [{"id": "agent", "name": "provider", "config": {"enabled": false}}]
                })],
                home_and_command_line_patches: Vec::new(),
            })
        }

        fn entries(&self) -> Vec<Entry> {
            vec![self.entry.clone()]
        }

        fn current_config(&self, entry: &Entry) -> Result<Config> {
            assert_eq!(entry, &self.entry);
            Ok(json!({"enabled": false}).as_object().unwrap().clone())
        }

        async fn validate(&self, entry: &Entry, config: &Config) -> Result<()> {
            assert_eq!(entry, &self.entry);
            assert_eq!(config["enabled"], true);
            Ok(())
        }

        async fn reconcile(&self, tree: ComposedEntries, required: Option<&str>) -> Result<()> {
            let step = self.attempts.fetch_add(1, Ordering::Relaxed);
            assert_eq!(required, (step == 1).then_some("agent"));
            let live = entry_config(&tree, &self.entry)?;
            assert_eq!(live["enabled"], step == 1);
            if step == 1 {
                assert!(read(&self.document)?.contains("true"));
                return Err(anyhow!("test provider declined new configuration"));
            }
            assert_eq!(read(&self.document)?, "# inherited options\n[]\n");
            Ok(())
        }
    }

    #[tokio::test]
    async fn rejected_reload_restores_profile_bytes_and_reconciles_previous_tree() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cordis.patch.yml");
        let original = "# inherited options\n[]\n";
        fs::write(&path, original).unwrap();
        let profile = Arc::new(Profile {
            document: path.clone(),
            entry: Entry {
                id: "agent".into(),
                name: "provider".into(),
                revision: 0,
            },
            attempts: AtomicUsize::new(0),
        });
        let editor = Editor::new(path.clone(), profile.clone(), Arc::new(Mutex::new(())));
        let error = editor
            .edit(&profile.entry, |mut current, inherited| {
                assert_eq!(current, inherited);
                current.insert("enabled".into(), Value::Bool(true));
                Ok(current)
            })
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "test provider declined new configuration"
        );
        assert_eq!(profile.attempts.load(Ordering::Relaxed), 3);
        assert_eq!(read(&path).unwrap(), original);
        assert!(!directory.path().join("package.json.lock").exists());
        assert!(!directory.path().join(".dsh-profile.lock").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
