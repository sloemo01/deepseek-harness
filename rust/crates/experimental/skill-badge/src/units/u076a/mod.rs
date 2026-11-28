//! Rust port of `packages/experimental/skill-badge` (unit `u076a`).
//!
//! Bundled `dsh-badge` skill provider. The skill registry itself is a
//! cross-lane capability; this unit owns the provider, its exact candidate and
//! loaded-definition behavior, its asset payloads, and the narrow registration
//! facade an integrated native `skills` service can implement.

use std::{
    io,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

use dsh_prelude::{async_trait, serde::Serialize, tokio};

/// Provider name reported on candidates and definitions.
pub const PROVIDER_NAME: &str = "dsh-badge";
/// Cordis plugin name exported as `name` by the TypeScript module.
pub const PLUGIN_NAME: &str = "skill-badge";
/// Cordis plugin name, using the same value as [`PLUGIN_NAME`].
pub const NAME: &str = PLUGIN_NAME;
/// Services required by the TypeScript function plugin (`inject`).
pub const INJECT: &[&str] = &["skills"];

/// npm package name of the source component.
pub const PACKAGE_NAME: &str = "@deepseek-ai/dsh-skill-badge";
/// npm package version at the migration base.
pub const PACKAGE_VERSION: &str = "0.2.3-alpha.2";
/// npm package description at the migration base.
pub const PACKAGE_DESCRIPTION: &str = "Bundled dsh badge skill provider for DeepSeek Harness";
/// Component icon path declared in `package.json`.
pub const PACKAGE_ICON: &str = "./icon.svg";
/// Raw `package.json` payload, embedded verbatim.
pub const PACKAGE_JSON: &str = include_str!("pkg/package.json");
/// Official component icon artwork, embedded verbatim.
pub const ICON_SVG: &str = include_str!("pkg/icon.svg");

/// Rank of bundled skills in the skill service (`BUNDLED_SKILL_RANK`).
pub const BUNDLED_SKILL_RANK: u32 = 600;
/// The skill body markdown at compile time, embedded verbatim from the package
/// assets. Runtime loading reads the asset file again, matching `readFile`.
pub const SKILL_BODY: &str = include_str!("pkg/assets/dsh-badge.md");
/// Official 726×120 PNG payload, embedded byte-for-byte.
pub const BADGE_PNG: &[u8] = include_bytes!("pkg/assets/dsh-badge.png");
/// Width of the source PNG in pixels.
pub const BADGE_PNG_WIDTH: u32 = 726;
/// Height of the source PNG in pixels.
pub const BADGE_PNG_HEIGHT: u32 = 120;
/// Render width required by the skill instructions in pixels.
pub const BADGE_RENDER_WIDTH: u32 = 121;
/// Render height required by the skill instructions in pixels.
pub const BADGE_RENDER_HEIGHT: u32 = 20;
/// Shields.io badge URL required by the skill instructions.
pub const SHIELDS_URL: &str = "https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white";
/// Project URL the badge links to by default.
pub const PROJECT_URL: &str = "https://github.com/deepseek-ai/deepseek-harness";

/// One packaged locale payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocaleFile {
    /// BCP-47 language tag used in the package export path.
    pub language: &'static str,
    /// Exact locale JSON payload.
    pub json: &'static str,
}

/// Every locale file shipped by the TypeScript package, in path order.
pub const LOCALES: &[LocaleFile] = &[
    LocaleFile {
        language: "de",
        json: include_str!("pkg/locale/de.json"),
    },
    LocaleFile {
        language: "en",
        json: include_str!("pkg/locale/en.json"),
    },
    LocaleFile {
        language: "es",
        json: include_str!("pkg/locale/es.json"),
    },
    LocaleFile {
        language: "fr",
        json: include_str!("pkg/locale/fr.json"),
    },
    LocaleFile {
        language: "ja",
        json: include_str!("pkg/locale/ja.json"),
    },
    LocaleFile {
        language: "pt",
        json: include_str!("pkg/locale/pt.json"),
    },
    LocaleFile {
        language: "ru",
        json: include_str!("pkg/locale/ru.json"),
    },
    LocaleFile {
        language: "zh",
        json: include_str!("pkg/locale/zh.json"),
    },
];

/// Model- and user-facing invocation flags of the bundled skill.
pub const MODEL_INVOCABLE: bool = true;
/// Whether users may invoke the skill directly.
pub const USER_INVOCABLE: bool = true;

/// The candidate description, verbatim — model-visible contract text.
pub const DESCRIPTION: &str = "Add the official “powered by dsh” badge to documents, pull requests, merge requests, and other content produced with DeepSeek Harness. Use whenever creating a pull request or merge request. Also use when the user asks for a dsh badge, powered-by-dsh attribution, or a reusable dsh badge asset or snippet.";

/// Invocation metadata of a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillInvocation {
    /// Whether the model may invoke the skill.
    pub model_invocable: bool,
    /// Whether the user may invoke the skill.
    pub user_invocable: bool,
}

/// How a skill's resource files are addressed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum SkillResourceBase {
    /// A directory on the host filesystem.
    Directory {
        /// Directory path in platform syntax, including the trailing separator
        /// produced by `fileURLToPath()` for a directory URL.
        path: String,
    },
    /// An absolute or relative URL base.
    Url {
        /// URL text used to resolve resources.
        url: String,
    },
    /// A provider-specific opaque resource location.
    Opaque {
        /// Human-readable resource location description.
        description: String,
    },
}

/// Opaque provider-owned candidate locator. The TypeScript provider uses a
/// file `URL`; JSON serialization of that object is its href string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillLocator {
    /// File URL of the skill body markdown.
    FileUrl(String),
}

impl SkillLocator {
    /// Return the opaque locator text.
    pub fn as_str(&self) -> &str {
        match self {
            Self::FileUrl(url) => url,
        }
    }
}

impl Serialize for SkillLocator {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

/// Lookup context accepted by the cross-lane skill provider interface. This
/// provider is workspace- and cancellation-independent and intentionally
/// ignores every option, exactly like the TypeScript implementation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillLookupOptions {
    /// Workspace selector supplied by the registry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Facade of `dsh-skill`'s `SkillCandidate` for the one bundled candidate.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillCandidate {
    /// Skill name.
    pub name: &'static str,
    /// Model-visible description.
    pub description: &'static str,
    /// Invocation flags.
    pub invocation: SkillInvocation,
    /// Owning provider name.
    pub provider: &'static str,
    /// Source class; bundled for shipped skills.
    pub source: &'static str,
    /// Where auxiliary resources live.
    pub resource_base: SkillResourceBase,
    /// Ordering rank; bundled skills use [`BUNDLED_SKILL_RANK`].
    pub rank: u32,
    /// Opaque provider-owned body locator.
    pub locator: SkillLocator,
}

/// A fully loaded skill definition: the canonical candidate metadata plus its
/// current body content read from disk.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillDefinition {
    /// Skill name.
    pub name: &'static str,
    /// Model-visible description.
    pub description: &'static str,
    /// Invocation flags.
    pub invocation: SkillInvocation,
    /// Owning provider name.
    pub provider: &'static str,
    /// Source class.
    pub source: &'static str,
    /// Where auxiliary resources live.
    pub resource_base: SkillResourceBase,
    /// The skill body markdown.
    pub content: String,
}

const INVOCATION: SkillInvocation = SkillInvocation {
    model_invocable: MODEL_INVOCABLE,
    user_invocable: USER_INVOCABLE,
};

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::Normal(_) => normalized.push(component.as_os_str()),
            Component::RootDir => {
                if normalized.as_os_str().is_empty() {
                    normalized.push(component.as_os_str());
                } else {
                    let mut rooted = normalized.into_os_string();
                    rooted.push(std::path::MAIN_SEPARATOR_STR);
                    normalized = PathBuf::from(rooted);
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
        }
    }
    normalized
}

fn package_assets_path() -> PathBuf {
    normalize_path(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/units/u076a/pkg/assets"))
}

/// Absolute directory containing the packaged skill resources, expressed in
/// platform path syntax and carrying the trailing separator produced by the
/// TypeScript `fileURLToPath(new URL('../assets/', import.meta.url))`.
pub fn resource_directory_path() -> String {
    let path = package_assets_path();
    let mut text = path.to_string_lossy().into_owned();
    if !text.ends_with(std::path::MAIN_SEPARATOR) {
        text.push(std::path::MAIN_SEPARATOR);
    }
    text
}

/// Absolute path of the skill body markdown.
pub fn skill_body_path() -> PathBuf {
    package_assets_path().join("dsh-badge.md")
}

fn file_url_byte_allowed(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'-' | b'.'
                | b'_'
                | b'!'
                | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'@'
                | b'/'
        )
}

/// Convert an absolute path to the href produced by `pathToFileURL`.
pub fn file_url_from_path(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let path_text = path.to_string_lossy().replace('\\', "/");
    let mut url = String::from("file://");
    if !path_text.starts_with('/') {
        url.push('/');
    }
    for byte in path_text.as_bytes() {
        if file_url_byte_allowed(*byte) {
            url.push(char::from(*byte));
        } else {
            url.push('%');
            url.push(char::from(HEX[usize::from(byte >> 4)]));
            url.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    url
}

/// File URL carried as the candidate's opaque body locator.
pub fn skill_body_url() -> String {
    file_url_from_path(&skill_body_path())
}

/// The constant `RESOURCE_BASE` value of the TypeScript module.
pub fn resource_base() -> SkillResourceBase {
    SkillResourceBase::Directory {
        path: resource_directory_path(),
    }
}

/// The one candidate this provider lists.
pub fn candidate() -> SkillCandidate {
    SkillCandidate {
        name: "dsh-badge",
        description: DESCRIPTION,
        invocation: INVOCATION,
        provider: PROVIDER_NAME,
        source: "bundled",
        resource_base: resource_base(),
        rank: BUNDLED_SKILL_RANK,
        locator: SkillLocator::FileUrl(skill_body_url()),
    }
}

async fn read_skill_body() -> io::Result<String> {
    let bytes = tokio::fs::read(skill_body_path()).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Narrow facade of the `dsh-skill` provider seam this package implements.
#[async_trait]
pub trait SkillProvider: Send + Sync {
    /// Provider name.
    fn name(&self) -> &'static str;
    /// List the provider's candidates without loading bodies.
    async fn list(&self, options: &SkillLookupOptions) -> Vec<SkillCandidate>;
    /// Load one candidate's full definition.
    async fn get(
        &self,
        candidate: &SkillCandidate,
        options: &SkillLookupOptions,
    ) -> io::Result<SkillDefinition>;
}

/// The bundled `dsh-badge` provider.
#[derive(Debug, Clone, Copy, Default)]
pub struct BadgeSkillProvider;

#[async_trait]
impl SkillProvider for BadgeSkillProvider {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    async fn list(&self, _options: &SkillLookupOptions) -> Vec<SkillCandidate> {
        vec![candidate()]
    }

    async fn get(
        &self,
        _candidate: &SkillCandidate,
        _options: &SkillLookupOptions,
    ) -> io::Result<SkillDefinition> {
        let content = read_skill_body().await?;
        Ok(SkillDefinition {
            name: "dsh-badge",
            description: DESCRIPTION,
            invocation: INVOCATION,
            provider: PROVIDER_NAME,
            source: "bundled",
            resource_base: resource_base(),
            content,
        })
    }
}

fn shared_provider() -> Arc<dyn SkillProvider> {
    static PROVIDER: OnceLock<Arc<dyn SkillProvider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| Arc::new(BadgeSkillProvider))
        .clone()
}

/// Factory passed to the skill registry, corresponding to
/// `() => provider` in the TypeScript `apply` body.
pub type SkillProviderFactory = Box<dyn FnOnce() -> Arc<dyn SkillProvider> + Send>;

/// Narrow registry capability consumed by the plugin's `apply` function. The
/// integrated skill service owns duplicate detection, scoped layering,
/// invalidation, and disposal; this unit only performs the exact registration
/// call.
pub trait SkillRegistryFacade: Send + Sync {
    /// Register the factory-created provider for the lifetime owned by the
    /// calling plugin context.
    fn register_provider(&self, create: SkillProviderFactory) -> dsh_prelude::anyhow::Result<()>;
}

/// Register the bundled `dsh-badge` provider on the skills registry. This is
/// the platform-neutral form of `ctx.skills.registerProvider(() => provider)`;
/// a native Cordis adapter supplies the registry half of `ctx` at integration.
pub fn apply(registry: &dyn SkillRegistryFacade) -> dsh_prelude::anyhow::Result<()> {
    registry.register_provider(Box::new(shared_provider))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{Value, json};
    use std::sync::Mutex;

    #[test]
    fn plugin_metadata_matches_package_exports() {
        assert_eq!(NAME, "skill-badge");
        assert_eq!(INJECT, &["skills"]);
        assert!(PACKAGE_JSON.contains("\"name\": \"@deepseek-ai/dsh-skill-badge\""));
        assert!(PACKAGE_JSON.contains("\"./locale/*.json\": \"./locale/*.json\""));
        assert!(PACKAGE_JSON.contains("\"icon\": \"./icon.svg\""));
    }

    #[test]
    fn component_assets_are_embedded_verbatim() {
        assert!(ICON_SVG.contains("<svg width=\"36\" height=\"36\""));
        assert!(ICON_SVG.contains("#4D6BFE"));
        assert_eq!(BADGE_PNG.len(), 12_339);
        assert_eq!(&BADGE_PNG[1..4], b"PNG");
        assert_eq!(
            u32::from_be_bytes(BADGE_PNG[16..20].try_into().expect("png width")),
            BADGE_PNG_WIDTH
        );
        assert_eq!(
            u32::from_be_bytes(BADGE_PNG[20..24].try_into().expect("png height")),
            BADGE_PNG_HEIGHT
        );
    }

    #[test]
    fn every_shipped_locale_is_present_with_dsh_title() {
        assert_eq!(LOCALES.len(), 8);
        for locale in LOCALES {
            let value: Value =
                dsh_prelude::serde_json::from_str(locale.json).expect("locale JSON must parse");
            assert_eq!(value["meta"]["title"], "DSH", "{}", locale.language);
        }
        assert!(
            LOCALES[1]
                .json
                .contains("Provide the official powered-by-DSH badge skill.")
        );
        assert!(
            LOCALES[7]
                .json
                .contains("提供官方 powered-by-DSH 徽章技能。")
        );
    }

    #[test]
    fn resource_paths_match_file_url_to_path_semantics() {
        let directory = resource_directory_path();
        assert!(Path::new(&directory).is_absolute(), "{directory}");
        assert!(directory.ends_with(std::path::MAIN_SEPARATOR));
        assert!(!directory.contains(".."));
        assert!(directory.ends_with(&format!(
            "skill-badge{}src{}units{}u076a{}pkg{}assets{}",
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR,
        )));

        let body = skill_body_path();
        assert!(body.is_absolute());
        assert_eq!(body.extension().and_then(|ext| ext.to_str()), Some("md"));
        assert!(skill_body_url().starts_with("file:///"));
        assert!(skill_body_url().ends_with("/skill-badge/src/units/u076a/pkg/assets/dsh-badge.md"));
    }

    #[test]
    fn file_url_encoding_matches_path_to_file_url() {
        let input = "/tmp/a-._~!$&'()*+,;=:@[]{}^`\"<>?#% |\\éb/f";
        assert_eq!(
            file_url_from_path(Path::new(input)),
            "file:///tmp/a-._%7E!$&'()*+,;=:@%5B%5D%7B%7D%5E%60%22%3C%3E%3F%23%25%20%7C%5C%C3%A9b/f"
        );
    }

    #[test]
    fn candidate_matches_the_typescript_candidate_shape() {
        let candidate = candidate();
        assert_eq!(candidate.name, "dsh-badge");
        assert_eq!(candidate.description, DESCRIPTION);
        assert_eq!(candidate.invocation.model_invocable, true);
        assert_eq!(candidate.invocation.user_invocable, true);
        assert_eq!(candidate.provider, "dsh-badge");
        assert_eq!(candidate.source, "bundled");
        assert_eq!(candidate.rank, BUNDLED_SKILL_RANK);
        assert_eq!(candidate.locator.as_str(), skill_body_url());
        assert_eq!(
            dsh_prelude::serde_json::to_value(&candidate).expect("candidate serializes"),
            json!({
                "name": "dsh-badge",
                "description": DESCRIPTION,
                "invocation": { "modelInvocable": true, "userInvocable": true },
                "provider": "dsh-badge",
                "source": "bundled",
                "resourceBase": { "kind": "directory", "path": resource_directory_path() },
                "rank": 600,
                "locator": skill_body_url(),
            })
        );
    }

    #[dsh_prelude::tokio::test]
    async fn provider_lists_one_bundled_candidate() {
        let provider = BadgeSkillProvider;
        assert_eq!(provider.name(), "dsh-badge");
        let list = provider.list(&SkillLookupOptions::default()).await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0], candidate());
    }

    #[dsh_prelude::tokio::test]
    async fn definition_reads_the_asset_body_and_uses_canonical_metadata() {
        let provider = BadgeSkillProvider;
        let mut foreign = candidate();
        foreign.description = "caller-supplied mutation must be ignored";
        foreign.source = "custom";
        foreign.resource_base = SkillResourceBase::Opaque {
            description: "caller supplied".to_string(),
        };
        let definition = provider
            .get(&foreign, &SkillLookupOptions::default())
            .await
            .expect("packaged skill body must load");
        assert_eq!(definition.description, DESCRIPTION);
        assert_eq!(definition.source, "bundled");
        assert_eq!(definition.resource_base, resource_base());
        assert_eq!(definition.content, SKILL_BODY);
        assert!(
            definition
                .content
                .contains("Preserve the badge's 121×20 dimensions")
        );
        assert!(definition.content.contains(SHIELDS_URL));
        assert!(definition.content.contains(PROJECT_URL));
    }

    #[dsh_prelude::tokio::test]
    async fn apply_registers_the_badge_provider_factory() {
        struct Registry {
            factories: Mutex<Vec<SkillProviderFactory>>,
        }

        impl SkillRegistryFacade for Registry {
            fn register_provider(
                &self,
                create: SkillProviderFactory,
            ) -> dsh_prelude::anyhow::Result<()> {
                self.factories
                    .lock()
                    .expect("registry lock poisoned")
                    .push(create);
                Ok(())
            }
        }

        let registry = Registry {
            factories: Mutex::new(Vec::new()),
        };
        apply(&registry).expect("registration succeeds");
        let create = registry
            .factories
            .lock()
            .expect("registry lock poisoned")
            .pop()
            .expect("one provider factory registered");
        let provider = create();
        assert!(Arc::ptr_eq(&provider, &shared_provider()));
        assert_eq!(provider.name(), PROVIDER_NAME);
        let listed = provider.list(&SkillLookupOptions::default()).await;
        assert_eq!(listed, vec![candidate()]);
    }
}
