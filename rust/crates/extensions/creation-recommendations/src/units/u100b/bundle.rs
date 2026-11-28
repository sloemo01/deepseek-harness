use dsh_prelude::{
    anyhow::{Context, Result, ensure},
    serde_json::{self, Value},
    uuid::Uuid,
    yaml_rust2::{
        Yaml, YamlLoader,
        parser::{Event, Parser},
    },
};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

pub const RESERVED_PREFIX: &str = "@dsh-local/view-";

/// Validate each emitted entry against the native product's contribution
/// format. The provider inspects data and paths without loading the plugin.
pub trait NativeEntries: Send + Sync {
    fn validate(&self, directory: &Path, manifest: &Value, entries: &[String]) -> Result<()>;
}

#[derive(Clone, Debug)]
pub struct ValidatedBundle {
    directory: PathBuf,
    name: String,
}

impl ValidatedBundle {
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}

pub(super) fn reserved_id(name: &str) -> Option<Uuid> {
    let suffix = name.strip_prefix(RESERVED_PREFIX)?;
    let id = Uuid::parse_str(suffix).ok()?;
    (id.hyphenated().to_string() == suffix).then_some(id)
}

fn contained_file(root: &Path, file: &Path) -> Result<PathBuf> {
    let path = fs::canonicalize(root.join(file))
        .with_context(|| format!("reading bundle file {}", file.display()))?;
    ensure!(
        path.starts_with(root) && path != root,
        "Generated bundle files must remain inside their reserved directory."
    );
    ensure!(path.is_file(), "Generated bundle entries must be files.");
    Ok(path)
}

fn patch_entries(contents: &str, name: &str) -> Result<Vec<String>> {
    let mut parser = Parser::new_from_str(contents);
    loop {
        match parser.next_token()?.0 {
            Event::StreamEnd => break,
            Event::Scalar(key, _, _, _) if key == "__jsExpr" => {
                dsh_prelude::anyhow::bail!("Generated patches cannot evaluate JavaScript.");
            }
            Event::Alias(_)
            | Event::Scalar(_, _, _, Some(_))
            | Event::SequenceStart(_, Some(_))
            | Event::MappingStart(_, Some(_)) => {
                dsh_prelude::anyhow::bail!(
                    "Generated patches must use plain YAML without aliases, custom tags or includes."
                );
            }
            _ => {}
        }
    }
    let documents = YamlLoader::load_from_str(contents)?;
    let [Yaml::Array(operations)] = documents.as_slice() else {
        dsh_prelude::anyhow::bail!("Generated bundles require one insert-only patch.");
    };
    ensure!(!operations.is_empty(), "Generated patch cannot be empty.");
    let mut ids = HashSet::new();
    let mut entries = Vec::new();
    let id_prefix = format!("{name}:");
    let subpath_prefix = format!("{name}/");
    for operation in operations {
        let map = operation
            .as_hash()
            .filter(|mapping| mapping.len() == 1)
            .context("Generated patches may only insert rows.")?;
        let rows = map
            .get(&Yaml::String("insert".into()))
            .and_then(Yaml::as_vec)
            .filter(|rows| !rows.is_empty())
            .context("Generated patches must insert at least one row per operation.")?;
        for row in rows {
            let mapping = row
                .as_hash()
                .context("Generated patch row must be a mapping.")?;
            ensure!(
                mapping
                    .get(&Yaml::String("group".into()))
                    .is_none_or(|value| value.as_bool() == Some(false)),
                "Generated bundle rows cannot be groups."
            );
            let id = row["id"]
                .as_str()
                .context("Generated bundle row needs an id.")?;
            let entry = row["name"]
                .as_str()
                .context("Generated bundle row needs a name.")?;
            ensure!(
                id.starts_with(&id_prefix)
                    && ids.insert(id)
                    && (entry == name || entry.starts_with(&subpath_prefix)),
                "Generated bundles must add uniquely named rows from their own package."
            );
            entries.push(entry.to_owned());
        }
    }
    Ok(entries)
}

pub fn validate(
    directory: &Path,
    name: &str,
    native: &dyn NativeEntries,
) -> Result<ValidatedBundle> {
    ensure!(
        reserved_id(name).is_some(),
        "Generated bundle identity is outside the reserved namespace."
    );
    let directory = fs::canonicalize(directory)?;
    let manifest: Value = serde_json::from_slice(&fs::read(contained_file(
        &directory,
        Path::new("package.json"),
    )?)?)?;
    ensure!(
        manifest["name"].as_str() == Some(name)
            && manifest["version"]
                .as_str()
                .is_some_and(|version| !version.is_empty()),
        "Generated bundle manifest must use its reserved name and a version."
    );
    ensure!(
        manifest
            .pointer("/dsh/bundle/patch")
            .and_then(Value::as_str)
            == Some("./cordis.patch.yml"),
        "Generated bundle manifest must declare ./cordis.patch.yml."
    );
    ensure!(
        manifest.pointer("/dsh/client").is_none(),
        "Generated pages require a native view contribution."
    );
    let patch = contained_file(&directory, Path::new("cordis.patch.yml"))?;
    let entries = patch_entries(&fs::read_to_string(patch)?, name)?;
    visit(&directory, &directory, None)?;
    native.validate(&directory, &manifest, &entries)?;
    Ok(ValidatedBundle {
        directory,
        name: name.to_owned(),
    })
}

pub(super) fn private_directory(path: &Path, recursive: bool) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(recursive).create(path)
}

pub(super) fn copy(
    source: &ValidatedBundle,
    destination: &Path,
    native: &dyn NativeEntries,
) -> Result<ValidatedBundle> {
    private_directory(destination, false)?;
    let result = visit(source.directory(), source.directory(), Some(destination))
        .and_then(|()| validate(destination, source.name(), native));
    if result.is_err() {
        if let Err(error) = fs::remove_dir_all(destination) {
            dsh_prelude::tracing::warn!(%error, path = %destination.display(), "removing incomplete profile copy failed");
        }
    }
    result
}

fn visit(root: &Path, directory: &Path, target: Option<&Path>) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let output = target.map(|target| target.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let link = fs::read_link(&path)?;
            let resolved = fs::canonicalize(directory.join(&link))?;
            ensure!(
                link.is_relative() && resolved.starts_with(root) && resolved != root,
                "Generated bundle links must be relative and stay inside the bundle."
            );
            if let Some(output) = output {
                #[cfg(unix)]
                std::os::unix::fs::symlink(link, output)?;
                #[cfg(windows)]
                if resolved.is_dir() {
                    std::os::windows::fs::symlink_dir(link, output)?;
                } else {
                    std::os::windows::fs::symlink_file(link, output)?;
                }
            }
        } else if kind.is_dir() {
            if let Some(output) = &output {
                private_directory(output, false)?;
            }
            visit(root, &path, output.as_deref())?;
        } else {
            ensure!(
                kind.is_file(),
                "Generated bundles may contain only files, directories and portable links."
            );
            if let Some(output) = output {
                fs::copy(path, output)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct Native;

    impl NativeEntries for Native {
        fn validate(&self, directory: &Path, manifest: &Value, entries: &[String]) -> Result<()> {
            assert_eq!(entries, &[manifest["name"].as_str().unwrap()]);
            ensure!(
                directory.join("view.json").is_file(),
                "native contribution missing"
            );
            Ok(())
        }
    }

    #[test]
    fn only_private_insert_rows_and_native_entries_reach_the_validator() {
        let directory = tempfile::tempdir().unwrap();
        let name = format!("{RESERVED_PREFIX}{}", Uuid::new_v4());
        let patch = directory.path().join("cordis.patch.yml");
        fs::write(
            directory.path().join("package.json"),
            serde_json::to_vec(&json!({
                "name": name, "version": "1.0.0", "dsh": {"bundle": {"patch":"./cordis.patch.yml"}}
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(directory.path().join("view.json"), "{}").unwrap();
        for rejected in [
            format!("- insert: [{{id: '{name}:one', name: external/plugin}}]"),
            format!("- insert: [{{id: '{name}:one', name: '{name}', config: !!js false}}]"),
            format!(
                "- insert: [{{id: '{name}:one', name: '{name}', config: {{nested: {{__jsExpr: 'false'}}}}}}]"
            ),
            format!("- insert: [&row {{id: '{name}:one', name: '{name}'}}, *row]"),
            format!("- insert: [{{id: '{name}:one', name: '{name}'}}]\n  remove: [unrelated]"),
        ] {
            fs::write(&patch, rejected).unwrap();
            assert!(validate(directory.path(), &name, &Native).is_err());
        }
        fs::write(
            &patch,
            format!("- insert: [{{id: '{name}:one', name: '{name}'}}]"),
        )
        .unwrap();
        let validated = validate(directory.path(), &name, &Native).unwrap();
        let profile = tempfile::tempdir().unwrap();
        let destination = profile.path().join("generated");
        assert_eq!(
            copy(&validated, &destination, &Native).unwrap().name(),
            name
        );
        assert!(copy(&validated, &destination, &Native).is_err());
        assert!(destination.join("view.json").is_file());
    }
}
