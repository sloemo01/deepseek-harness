//! Profile configuration edits using raw Cordis YAML and transactional reconciliation.

use dsh_boot_hmr::units::u100a::{HMR_SERVICE, Hmr};
use dsh_cordis::{Context as CordisContext, Plugin, js_bridge::stringify_entry_yaml};
use dsh_prelude::{
    anyhow::{Context, Result, anyhow, ensure},
    async_trait,
    serde_json::{Map, Value, json},
    tokio::{self, sync::Mutex},
};
use dsh_vendor_include::units::u102a::{ComposedEntries, compose, parse_patch};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    str::FromStr,
    sync::Arc,
};
use yaml_edit::{Document, Mapping, YamlFile};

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
    pub profile_override: Config,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("Configuration entry is no longer available")]
    Unavailable,
    #[error("Configuration entry changed during reload")]
    Replaced,
    #[error("Configuration for {0:?} is overridden by a home patch or command-line overlay")]
    Masked(String),
    #[error("Configuration file changed during reload")]
    ConcurrentChange,
}

/// Implemented by the live profile owner. Reconciliation runs under the editor's exclusive gate.
#[async_trait]
pub trait LiveProfile: Send + Sync {
    fn layers(&self) -> Result<ProfileLayers>;
    fn entries(&self) -> Vec<Entry>;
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

    pub fn configuration(&self) -> Result<Vec<Configuration>> {
        let contents = read(&self.document)?;
        let patches = parse_patch(&contents, &self.document)?;
        let layers = self.profile.layers()?;
        let entries = self.profile.entries();
        entries
            .iter()
            .filter(|entry| unique_entry(&entries, entry))
            .map(|entry| {
                let inherited = inherited_config(&layers, &patches, entry)?;
                let profile_override = patches
                    .iter()
                    .rev()
                    .find(|row| matches_entry(row, entry) && row.get("config").is_some())
                    .map(config)
                    .unwrap_or_default();
                Ok(Configuration {
                    entry: entry.clone(),
                    inherited,
                    profile_override,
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
        let lock = directory.join(".dsh-profile.lock");
        let _file = tokio::task::spawn_blocking(move || lock_profile(&lock)).await??;
        ensure!(
            unique_entry(&self.profile.entries(), entry),
            EditError::Unavailable
        );
        let before = read(&self.document)?;
        let before_patches = parse_patch(&before, &self.document)?;
        let layers = self.profile.layers()?;
        let before_tree = effective_tree(&layers, &before_patches)?;
        let current = entry_config(&before_tree, entry)?;
        self.profile.reconcile(before_tree, None).await?;
        ensure!(
            unique_entry(&self.profile.entries(), entry),
            EditError::Replaced
        );
        let inherited = inherited_config(&layers, &before_patches, entry)?;
        let next = change(current, inherited.clone())?;
        self.profile.validate(entry, &next).await?;
        let after = edit_document(&before, entry, &next, next == inherited)?;
        let after_tree = effective_tree(&layers, &parse_patch(&after, &self.document)?)?;
        ensure!(
            entry_config(&after_tree, entry)? == next,
            EditError::Masked(entry.id.clone())
        );
        if before == after {
            return Ok(());
        }
        ensure!(read(&self.document)? == before, EditError::ConcurrentChange);
        persist(&self.document, &after)?;
        if let Err(error) = self.profile.reconcile(after_tree, Some(&entry.id)).await {
            persist(&self.document, &before).with_context(|| {
                format!("reconcile failed ({error:#}) and the patch could not be restored")
            })?;
            self.profile
                .reconcile(effective_tree(&layers, &before_patches)?, None)
                .await
                .with_context(|| {
                    format!(
                        "reconcile failed ({error:#}) and the restored patch could not be activated"
                    )
                })?;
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

fn lock_profile(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("open profile lock {}", path.display()))?;
    file.lock()
        .with_context(|| format!("lock {}", path.display()))?;
    Ok(file)
}

fn read(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(contents) => Ok(contents),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("[]\n".into()),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

fn persist(path: &Path, contents: &str) -> Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| anyhow!("profile patch has no parent directory"))?;
    let mut staging = tempfile::NamedTempFile::new_in(directory)?;
    staging.write_all(contents.as_bytes())?;
    staging.as_file().sync_all()?;
    staging
        .persist(path)
        .with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

fn unique_entry(entries: &[Entry], entry: &Entry) -> bool {
    let mut matches = entries.iter().filter(|candidate| candidate.id == entry.id);
    matches.next() == Some(entry) && matches.next().is_none()
}

fn matches_entry(row: &Value, entry: &Entry) -> bool {
    row["id"] == entry.id
        && row.get("insert").is_none()
        && row.get("name").is_none_or(|name| name == &entry.name)
}

fn config(row: &Value) -> Config {
    row["config"].as_object().cloned().unwrap_or_default()
}

fn find_entry<'a>(rows: &'a [Value], id: &str) -> Option<&'a Value> {
    for row in rows {
        if row["id"] == id {
            return Some(row);
        }
        if row["group"] == true
            && let Some(children) = row["config"].as_array()
            && let Some(found) = find_entry(children, id)
        {
            return Some(found);
        }
    }
    None
}

fn entry_config(tree: &ComposedEntries, entry: &Entry) -> Result<Config> {
    find_entry(&tree.entries, &entry.id)
        .filter(|row| row["name"] == entry.name)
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
    entry_config(&tree, entry)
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

fn edit_document(before: &str, entry: &Entry, next: &Config, reset: bool) -> Result<String> {
    let yaml = YamlFile::from_str(before).context("parse profile patch for editing")?;
    let rows = yaml
        .document()
        .and_then(|doc| doc.as_sequence())
        .ok_or_else(|| anyhow!("Profile patch must be a YAML sequence"))?;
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
            return Ok(yaml.to_string());
        }
    }
    if !reset {
        rows.push(mapping(
            &json!({"id": entry.id, "name": entry.name, "config": next}),
        )?);
    }
    Ok(yaml.to_string())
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
    }
}
