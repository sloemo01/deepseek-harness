//! Bundled Windows sandbox ACL diagnosis skill.
//!
//! The package owns a private filesystem copy of its resources so external
//! PowerShell can execute them even when the host packaging format hides the
//! original assets. The asset bytes below are copied verbatim from the
//! TypeScript package into this unit during migration.

use super::super::u108b::{AclError, AclResult};
use dsh_prelude::{async_trait, uuid::Uuid, yaml_rust2::YamlLoader};
use dsh_skill_skill::units::u031c::{
    BUNDLED_SKILL_RANK, SkillCandidate, SkillDefinition, SkillError, SkillErrorCode,
    SkillInvocationPolicy, SkillLookupOptions, SkillProvider, SkillProviderObservation,
    SkillRegistrationDisposer, SkillRegistry, SkillResourceBase, SkillSummary,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Bundled skill that diagnoses Windows sandbox ACL failures.
pub const ACL_DIAGNOSIS_SKILL: &str = "diagnose-windows-sandbox-acl";
/// Provider name this module registers the skill under.
pub const ACL_SKILL_PROVIDER: &str = "dsh-windows-acl";

const SKILL_MARKDOWN: &[u8] = include_bytes!("assets/diagnose-windows-sandbox-acl/SKILL.md");
const DIAGNOSE_SCRIPT: &[u8] =
    include_bytes!("assets/diagnose-windows-sandbox-acl/scripts/diagnose-windows-sandbox-acl.ps1");

/// Parsed model-visible portions of a skill markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSkill {
    pub description: String,
    pub content: String,
}

fn yaml_string_value(yaml: &dsh_prelude::yaml_rust2::Yaml, key: &str) -> Option<String> {
    match yaml {
        dsh_prelude::yaml_rust2::Yaml::Hash(hash) => hash.iter().find_map(|(name, value)| {
            if name.as_str() == Some(key) {
                value.as_str().map(str::to_owned)
            } else {
                None
            }
        }),
        _ => None,
    }
}

/// Parse YAML frontmatter and trim the markdown body exactly like the
/// TypeScript provider. Missing frontmatter or a missing/empty description is
/// a registration/load failure, never a silently empty skill.
pub fn parse_skill(raw: &str, path: &str) -> AclResult<ParsedSkill> {
    let bytes = raw.as_bytes();
    if !bytes.starts_with(b"---\n") && !bytes.starts_with(b"---\r\n") {
        return Err(AclError::message(format!(
            "dsh-sandbox-windows-acl: {path} has no YAML frontmatter"
        )));
    }
    let mut line_end = if bytes.starts_with(b"---\r\n") { 5 } else { 4 };
    let start = line_end;
    let mut closing: Option<(usize, usize)> = None;
    while line_end <= bytes.len() {
        let rest = &raw[line_end..];
        if rest.starts_with("---\r\n") {
            closing = Some((line_end, 5));
            break;
        }
        if rest.starts_with("---\n") {
            closing = Some((line_end, 4));
            break;
        }
        if rest == "---" {
            closing = Some((line_end, 3));
            break;
        }
        let Some(next) = raw[line_end..].find('\n').map(|index| line_end + index + 1) else {
            break;
        };
        line_end = next;
    }
    let Some((frontmatter_end, marker_len)) = closing else {
        return Err(AclError::message(format!(
            "dsh-sandbox-windows-acl: {path} has no YAML frontmatter"
        )));
    };
    let metadata_text = raw[start..frontmatter_end].trim_end_matches(['\r', '\n']);
    let metadata = match YamlLoader::load_from_str(metadata_text) {
        Ok(mut documents) => documents.pop(),
        Err(error) => return Err(AclError::message(error.to_string())),
    };
    let description = metadata
        .as_ref()
        .and_then(|yaml| yaml_string_value(yaml, "description"))
        .filter(|description| !description.is_empty());
    let Some(description) = description else {
        return Err(AclError::message(format!(
            "dsh-sandbox-windows-acl: {path} has no description"
        )));
    };
    let body_start = frontmatter_end + marker_len;
    Ok(ParsedSkill {
        description,
        content: raw[body_start..].trim().to_owned(),
    })
}

/// Private extracted resource directory. Dropping the last copy removes it,
/// mirroring the Cordis effect finalizer in the TypeScript registration.
#[derive(Debug)]
pub struct ExtractedAclSkill {
    directory: PathBuf,
}

impl ExtractedAclSkill {
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn locator(&self) -> PathBuf {
        self.directory.join("SKILL.md")
    }
}

impl Drop for ExtractedAclSkill {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> AclResult<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    Ok(())
}

/// Extract the bundled skill and PowerShell script into a caller-private
/// temporary directory. Missing/invalid packaged assets fail before a provider
/// is exposed.
pub fn extract_acl_skill_resources() -> AclResult<ExtractedAclSkill> {
    // Node mkdtemp appends exactly six base-62 characters to the prefix.
    const ALPHABET: &[u8; 62] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let uuid_bytes = *Uuid::new_v4().as_bytes();
    let mut random = u64::from_le_bytes(uuid_bytes[..8].try_into().expect("slice length"));
    let suffix = (0..6)
        .map(|_| {
            let ch = ALPHABET[(random % 62) as usize] as char;
            random /= 62;
            ch
        })
        .collect::<String>();
    let root = std::env::temp_dir().join(format!("dsh-acl-skill-{suffix}"));
    fs::create_dir(&root)?;
    let result = (|| {
        fs::create_dir(root.join("scripts"))?;
        write_private(&root.join("SKILL.md"), SKILL_MARKDOWN)?;
        write_private(
            &root
                .join("scripts")
                .join("diagnose-windows-sandbox-acl.ps1"),
            DIAGNOSE_SCRIPT,
        )?;
        let locator = root.join("SKILL.md");
        let raw = fs::read_to_string(&locator)?;
        parse_skill(&raw, &locator.to_string_lossy())?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&root);
        return Err(error);
    }
    Ok(ExtractedAclSkill { directory: root })
}

fn candidate(directory: &Path, description: String) -> SkillCandidate {
    SkillCandidate {
        summary: SkillSummary {
            path: Some(directory.join("SKILL.md").to_string_lossy().into_owned()),
            name: ACL_DIAGNOSIS_SKILL.to_owned(),
            description,
            when_to_use: None,
            invocation: SkillInvocationPolicy {
                model_invocable: true,
                user_invocable: true,
            },
            source: "bundled".to_owned(),
            provider: ACL_SKILL_PROVIDER.to_owned(),
            resource_base: Some(SkillResourceBase::Directory {
                path: directory.to_string_lossy().into_owned(),
            }),
        },
        rank: BUNDLED_SKILL_RANK,
        locator: Arc::new(directory.join("SKILL.md").to_string_lossy().into_owned()),
        metadata: None,
    }
}

/// Bundled provider backed by the extracted private resource directory.
pub struct AclDiagnosisSkillProvider {
    resources: ExtractedAclSkill,
    candidate: SkillCandidate,
}

impl AclDiagnosisSkillProvider {
    pub fn new() -> AclResult<Self> {
        let resources = extract_acl_skill_resources()?;
        let locator = resources.locator();
        let raw = fs::read_to_string(&locator)?;
        let parsed = parse_skill(&raw, &locator.to_string_lossy())?;
        let candidate = candidate(resources.directory(), parsed.description);
        Ok(Self {
            resources,
            candidate,
        })
    }

    pub fn resource_directory(&self) -> &Path {
        self.resources.directory()
    }
}

#[async_trait]
impl SkillProvider for AclDiagnosisSkillProvider {
    fn name(&self) -> &str {
        ACL_SKILL_PROVIDER
    }

    async fn list(
        &self,
        _options: &SkillLookupOptions,
    ) -> Result<SkillProviderObservation, SkillError> {
        Ok(SkillProviderObservation {
            candidates: vec![self.candidate.clone()],
            complete: true,
        })
    }

    async fn get(
        &self,
        entry: &SkillCandidate,
        _options: &SkillLookupOptions,
    ) -> Result<Option<SkillDefinition>, SkillError> {
        let locator = entry
            .locator
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_else(|| self.resources.locator().to_string_lossy().into_owned());
        let raw = fs::read_to_string(&locator)
            .map_err(|error| SkillError::new(error.to_string(), SkillErrorCode::SkillReadFailed))?;
        let parsed = parse_skill(&raw, &locator).map_err(|error| {
            SkillError::new(error.to_string(), SkillErrorCode::SkillInvalidDefinition)
        })?;
        Ok(Some(SkillDefinition {
            summary: entry.summary.clone(),
            content: parsed.content,
            metadata: entry.metadata.as_ref().map(|value| (**value).clone()),
        }))
    }
}

/// Register the bundled diagnosis skill with the shared skill registry.
///
/// The provider owns the extracted resource directory; unregistering drops the
/// provider and its `Drop` implementation removes that private copy, matching
/// the composite Cordis effect finalizer in the TypeScript source.
pub fn register_acl_diagnosis_skill(
    registry: &Arc<SkillRegistry>,
) -> Result<SkillRegistrationDisposer, SkillError> {
    let provider = AclDiagnosisSkillProvider::new().map_err(|error| {
        SkillError::new(error.to_string(), SkillErrorCode::SkillInvalidDefinition)
    })?;
    registry.register_provider(None, move |_control| Arc::new(provider))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter_and_trims_body() {
        let parsed = parse_skill(
            "---\ndescription: 'Use it.'\n---\n\nBody text\n",
            "SKILL.md",
        )
        .unwrap();
        assert_eq!(parsed.description, "Use it.");
        assert_eq!(parsed.content, "Body text");
    }

    #[test]
    fn rejects_missing_frontmatter_and_description() {
        assert!(
            parse_skill("# Invalid", "x")
                .unwrap_err()
                .to_string()
                .contains("has no YAML frontmatter")
        );
        assert!(
            parse_skill("---\nnull\n---\nBody", "x")
                .unwrap_err()
                .to_string()
                .contains("has no description")
        );
        assert!(
            parse_skill("---\ndescription: ''\n---\nBody", "x")
                .unwrap_err()
                .to_string()
                .contains("has no description")
        );
    }

    #[test]
    fn extraction_copies_assets_and_drop_removes_directory() {
        let extracted = extract_acl_skill_resources().unwrap();
        let directory = extracted.directory().to_path_buf();
        assert_eq!(
            fs::read(directory.join("SKILL.md")).unwrap(),
            SKILL_MARKDOWN
        );
        assert_eq!(
            fs::read(directory.join("scripts/diagnose-windows-sandbox-acl.ps1")).unwrap(),
            DIAGNOSE_SCRIPT
        );
        drop(extracted);
        assert!(!directory.exists());
    }

    #[test]
    fn registry_registration_lists_loads_and_disposes_resource_copy() {
        use dsh_skill_skill::units::u031c::{NoopLogger, SkillRegistryConfig, SkillViewOptions};
        let registry = SkillRegistry::new(SkillRegistryConfig::default(), Arc::new(NoopLogger));
        let registration = register_acl_diagnosis_skill(&registry).unwrap();
        let options = SkillViewOptions::default();
        let listed = dsh_prelude::futures::executor::block_on(registry.list(&options)).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, ACL_DIAGNOSIS_SKILL);
        assert_eq!(listed[0].provider, ACL_SKILL_PROVIDER);
        let loaded =
            dsh_prelude::futures::executor::block_on(registry.get(ACL_DIAGNOSIS_SKILL, &options))
                .unwrap()
                .expect("registered skill must load");
        assert!(
            loaded
                .content
                .contains("scripts\\diagnose-windows-sandbox-acl.ps1")
        );
        let Some(SkillResourceBase::Directory { path }) = loaded.summary.resource_base.clone()
        else {
            panic!("resource base must be the extracted directory")
        };
        assert!(Path::new(&path).exists());
        registration.dispose();
        assert!(
            dsh_prelude::futures::executor::block_on(registry.list(&options))
                .unwrap()
                .is_empty()
        );
        assert!(!Path::new(&path).exists());
    }

    #[test]
    fn bundled_content_names_the_script_and_stays_below_prune_room() {
        let raw = std::str::from_utf8(SKILL_MARKDOWN).unwrap();
        let parsed = parse_skill(raw, "bundled SKILL.md").unwrap();
        assert!(
            parsed
                .content
                .contains("scripts\\diagnose-windows-sandbox-acl.ps1")
        );
        assert!(parsed.content.len() < 7_000);
    }
}
