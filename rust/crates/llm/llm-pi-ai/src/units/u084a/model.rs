//! pi-ai provider/model metadata vocabulary and the installed catalog snapshot.
//!
//! The JSON snapshot is extracted mechanically from the exact installed pi-ai
//! release used by the TypeScript oracle. Model fields this crate does not
//! understand remain in `extra`, mirroring the oracle's spread-not-enumerate
//! preservation rule.

use std::sync::OnceLock;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use dsh_llm_llm::units::u085a::ModelModality;

/// One request modality a pi-ai model may accept.
pub type PiAiModality = ModelModality;

/// pi-ai thinking levels in canonical escalation order.
pub const THINKING_LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Reasoning-dispatch wire formats a profile may name, most-reached first.
pub const SUPPORTED_THINKING_FORMATS: [&str; 11] = [
    "openai",
    "deepseek",
    "openrouter",
    "together",
    "baseten",
    "zai",
    "qwen",
    "chat-template",
    "qwen-chat-template",
    "string-thinking",
    "ant-ling",
];

/// Output-cap field spellings pi-ai accepts.
pub const MAX_TOKENS_FIELDS: [&str; 2] = ["max_completion_tokens", "max_tokens"];

/// Reasoning-budget field spellings pi-ai accepts.
pub const THINKING_TOKEN_BUDGET_FIELDS: [&str; 3] = [
    "thinking_token_budget",
    "thinking_budget",
    "thinking_budget_tokens",
];

/// Prompt-cache marker conventions pi-ai accepts.
pub const CACHE_CONTROL_FORMATS: [&str; 1] = ["anthropic"];

/// Request-state placeholders a `chat_template_kwargs` value may name.
pub const CHAT_TEMPLATE_VARS: [&str; 3] =
    ["thinking.enabled", "thinking.effort", "thinking.budget"];

/// A materialized pi-ai model. Core fields are typed; upstream extensions stay verbatim in `extra`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiModel {
    pub id: String,
    pub name: String,
    pub api: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub provider: String,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub input: Vec<PiAiModality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PiAiModel {
    pub fn compat(&self) -> Option<&Map<String, Value>> {
        self.extra.get("compat").and_then(Value::as_object)
    }

    pub fn compat_mut(&mut self) -> Option<&mut Map<String, Value>> {
        self.extra.get_mut("compat").and_then(Value::as_object_mut)
    }

    pub fn thinking_level_map(&self) -> Option<&Map<String, Value>> {
        self.extra
            .get("thinkingLevelMap")
            .and_then(Value::as_object)
    }

    pub fn cost(&self) -> Option<&Value> {
        self.extra.get("cost")
    }

    /// Apply the explicit reasoning result, preserving all unrelated upstream fields.
    pub fn set_reasoning_resolution(
        &mut self,
        reasoning: bool,
        map: Option<IndexMap<String, Value>>,
    ) {
        self.reasoning = reasoning;
        if let Some(map) = map {
            self.extra.insert(
                "thinkingLevelMap".into(),
                Value::Object(map.into_iter().collect::<Map<_, _>>()),
            );
        }
    }

    /// Replace the compat block only when configuration actually supplies one.
    pub fn set_compat(&mut self, compat: IndexMap<String, Value>) {
        self.extra.insert(
            "compat".into(),
            Value::Object(compat.into_iter().collect::<Map<_, _>>()),
        );
    }
}

/// Installed catalog provider facts needed by catalog materialization.
/// Provider execution methods remain owned by the pi-ai runtime unit.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiCatalogProvider {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, rename = "hasOAuth")]
    pub has_oauth: bool,
    /// Display name of the provider's api-key auth method, when it offers one.
    /// Extracted mechanically with the rest of the snapshot; `openai-codex` is
    /// the one installed provider offering none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_name: Option<String>,
    /// Display name of the provider's OAuth method when `hasOAuth` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_name: Option<String>,
    #[serde(default)]
    pub all_model_count: usize,
    #[serde(default)]
    pub chat_models: Vec<PiAiModel>,
}

impl PiAiCatalogProvider {
    /// Whether this adapter serves the provider: it has a chat model, or no
    /// cataloged non-chat model that would prove it is exclusively non-chat.
    pub fn serves_chat(&self) -> bool {
        !self.chat_models.is_empty() || self.all_model_count == 0
    }
}

#[derive(Deserialize)]
struct EmbeddedCatalog {
    providers: Vec<PiAiCatalogProvider>,
}

fn embedded_catalog() -> &'static [PiAiCatalogProvider] {
    static CATALOG: OnceLock<Vec<PiAiCatalogProvider>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str::<EmbeddedCatalog>(include_str!("catalog-data.json"))
            .expect("embedded pi-ai catalog JSON must parse")
            .providers
    })
}

/// Served installed catalog providers in upstream catalog order.
pub fn catalog_providers() -> &'static [PiAiCatalogProvider] {
    static SERVED: OnceLock<Vec<PiAiCatalogProvider>> = OnceLock::new();
    SERVED.get_or_init(|| {
        embedded_catalog()
            .iter()
            .filter(|provider| provider.serves_chat())
            .cloned()
            .collect()
    })
}

/// One served installed catalog provider by route id.
pub fn catalog_provider(provider: &str) -> Option<&'static PiAiCatalogProvider> {
    catalog_providers()
        .iter()
        .find(|entry| entry.id == provider)
}

/// Every served catalog provider id in catalog order.
pub fn catalog_provider_ids() -> Vec<String> {
    catalog_providers()
        .iter()
        .map(|provider| provider.id.clone())
        .collect()
}

/// Every embedded catalog provider id in catalog order, including providers
/// this adapter does not serve. Generated metadata covers all of them, so the
/// drift check reads this unfiltered list.
pub fn embedded_catalog_provider_ids() -> Vec<String> {
    embedded_catalog()
        .iter()
        .map(|provider| provider.id.clone())
        .collect()
}

/// Installed chat models for one route, keyed by model id and preserving catalog order.
pub fn catalog_models(provider: &str) -> IndexMap<String, PiAiModel> {
    let Some(provider) = catalog_provider(provider) else {
        return IndexMap::new();
    };
    provider
        .chat_models
        .iter()
        .map(|model| (model.id.clone(), model.clone()))
        .collect()
}

/// Generated display metadata for one catalog provider: endpoint/environment facts only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiProviderInfo {
    pub id: String,
    pub env: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "defaultBaseURL"
    )]
    pub default_base_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "baseURLEnv"
    )]
    pub base_url_env: Option<Vec<String>>,
}

fn info(id: &str, env: &[&str], default: Option<&str>, base_env: &[&str]) -> PiAiProviderInfo {
    PiAiProviderInfo {
        id: id.into(),
        env: env.iter().map(|value| (*value).to_owned()).collect(),
        default_base_url: default.map(str::to_owned),
        base_url_env: (!base_env.is_empty())
            .then(|| base_env.iter().map(|value| (*value).to_owned()).collect()),
    }
}

/// Exact generated provider metadata from `provider-data.generated.ts`, in catalog order.
pub fn provider_data() -> Vec<PiAiProviderInfo> {
    vec![
        info(
            "amazon-bedrock",
            &[
                "AWS_BEARER_TOKEN_BEDROCK",
                "AWS_PROFILE",
                "AWS_ACCESS_KEY_ID",
                "AWS_SECRET_ACCESS_KEY",
                "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
                "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                "AWS_WEB_IDENTITY_TOKEN_FILE",
            ],
            None,
            &["AWS_REGION", "AWS_DEFAULT_REGION"],
        ),
        info(
            "ant-ling",
            &["ANT_LING_API_KEY"],
            Some("https://api.ant-ling.com/v1"),
            &[],
        ),
        info(
            "anthropic",
            &[
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_OAUTH_TOKEN",
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_FEDERATION_RULE_ID",
                "ANTHROPIC_ORGANIZATION_ID",
                "ANTHROPIC_IDENTITY_TOKEN_FILE",
                "ANTHROPIC_SERVICE_ACCOUNT_ID",
                "ANTHROPIC_WORKSPACE_ID",
            ],
            Some("https://api.anthropic.com"),
            &[],
        ),
        info(
            "azure",
            &["AZURE_OPENAI_API_KEY"],
            None,
            &["AZURE_OPENAI_BASE_URL", "AZURE_OPENAI_RESOURCE_NAME"],
        ),
        info(
            "baseten",
            &["BASETEN_API_KEY"],
            Some("https://inference.baseten.co/v1"),
            &[],
        ),
        info(
            "cerebras",
            &["CEREBRAS_API_KEY"],
            Some("https://api.cerebras.ai/v1"),
            &[],
        ),
        info(
            "cloudflare-ai-gateway",
            &[
                "CLOUDFLARE_API_KEY",
                "CLOUDFLARE_ACCOUNT_ID",
                "CLOUDFLARE_GATEWAY_ID",
            ],
            None,
            &["CLOUDFLARE_ACCOUNT_ID", "CLOUDFLARE_GATEWAY_ID"],
        ),
        info(
            "cloudflare-workers-ai",
            &["CLOUDFLARE_API_KEY", "CLOUDFLARE_ACCOUNT_ID"],
            None,
            &["CLOUDFLARE_ACCOUNT_ID"],
        ),
        info(
            "deepseek",
            &["DEEPSEEK_API_KEY"],
            Some("https://api.deepseek.com"),
            &[],
        ),
        info(
            "fireworks",
            &["FIREWORKS_API_KEY"],
            Some("https://api.fireworks.ai/inference"),
            &[],
        ),
        info(
            "github-copilot",
            &["COPILOT_GITHUB_TOKEN"],
            Some("https://api.individual.githubcopilot.com"),
            &[],
        ),
        info(
            "google",
            &["GEMINI_API_KEY"],
            Some("https://generativelanguage.googleapis.com/v1beta"),
            &[],
        ),
        info(
            "google-vertex",
            &[
                "GOOGLE_CLOUD_API_KEY",
                "GOOGLE_APPLICATION_CREDENTIALS",
                "GOOGLE_CLOUD_PROJECT",
                "GCLOUD_PROJECT",
                "GOOGLE_CLOUD_LOCATION",
            ],
            None,
            &[
                "GOOGLE_CLOUD_PROJECT",
                "GCLOUD_PROJECT",
                "GOOGLE_CLOUD_LOCATION",
            ],
        ),
        info(
            "groq",
            &["GROQ_API_KEY"],
            Some("https://api.groq.com/openai/v1"),
            &[],
        ),
        info(
            "huggingface",
            &["HF_TOKEN"],
            Some("https://router.huggingface.co/v1"),
            &[],
        ),
        info(
            "kimi-coding",
            &["KIMI_API_KEY"],
            Some("https://api.kimi.com/coding/v1"),
            &[],
        ),
        info(
            "meta",
            &["META_API_KEY"],
            Some("https://api.meta.ai/v1"),
            &[],
        ),
        info(
            "minimax",
            &["MINIMAX_API_KEY"],
            Some("https://api.minimax.io/anthropic"),
            &[],
        ),
        info(
            "minimax-cn",
            &["MINIMAX_CN_API_KEY"],
            Some("https://api.minimaxi.com/anthropic"),
            &[],
        ),
        info(
            "mistral",
            &["MISTRAL_API_KEY"],
            Some("https://api.mistral.ai"),
            &[],
        ),
        info(
            "moonshotai",
            &["MOONSHOT_API_KEY"],
            Some("https://api.moonshot.ai/v1"),
            &[],
        ),
        info(
            "moonshotai-cn",
            &["MOONSHOT_API_KEY"],
            Some("https://api.moonshot.cn/v1"),
            &[],
        ),
        info(
            "nvidia",
            &["NVIDIA_API_KEY"],
            Some("https://integrate.api.nvidia.com/v1"),
            &[],
        ),
        info(
            "openai",
            &["OPENAI_API_KEY"],
            Some("https://api.openai.com/v1"),
            &[],
        ),
        info(
            "openai-codex",
            &[],
            Some("https://chatgpt.com/backend-api"),
            &[],
        ),
        info("opencode", &["OPENCODE_API_KEY"], None, &[]),
        info("opencode-go", &["OPENCODE_API_KEY"], None, &[]),
        info(
            "openrouter",
            &["OPENROUTER_API_KEY"],
            Some("https://openrouter.ai/api/v1"),
            &[],
        ),
        info(
            "qwen-token-plan",
            &["QWEN_TOKEN_PLAN_API_KEY"],
            Some("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"),
            &[],
        ),
        info(
            "qwen-token-plan-cn",
            &["QWEN_TOKEN_PLAN_CN_API_KEY"],
            Some("https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1"),
            &[],
        ),
        info(
            "qwen-token-plan-individual",
            &["QWEN_TOKEN_PLAN_API_KEY"],
            Some("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"),
            &[],
        ),
        info(
            "radius",
            &["RADIUS_API_KEY"],
            Some("https://radius.pi.dev/v1"),
            &[],
        ),
        info(
            "together",
            &["TOGETHER_API_KEY"],
            Some("https://api.together.ai/v1"),
            &[],
        ),
        info("typesafe", &["TYPESAFE_API_KEY"], None, &[]),
        info(
            "vercel-ai-gateway",
            &["AI_GATEWAY_API_KEY"],
            Some("https://ai-gateway.vercel.sh"),
            &[],
        ),
        info("xai", &["XAI_API_KEY"], Some("https://api.x.ai/v1"), &[]),
        info(
            "xiaomi",
            &["XIAOMI_API_KEY"],
            Some("https://api.xiaomimimo.com/v1"),
            &[],
        ),
        info(
            "xiaomi-token-plan-ams",
            &["XIAOMI_TOKEN_PLAN_AMS_API_KEY"],
            Some("https://token-plan-ams.xiaomimimo.com/v1"),
            &[],
        ),
        info(
            "xiaomi-token-plan-cn",
            &["XIAOMI_TOKEN_PLAN_CN_API_KEY"],
            Some("https://token-plan-cn.xiaomimimo.com/v1"),
            &[],
        ),
        info(
            "xiaomi-token-plan-sgp",
            &["XIAOMI_TOKEN_PLAN_SGP_API_KEY"],
            Some("https://token-plan-sgp.xiaomimimo.com/v1"),
            &[],
        ),
        info(
            "zai",
            &["ZAI_API_KEY"],
            Some("https://api.z.ai/api/coding/paas/v4"),
            &[],
        ),
        info(
            "zai-coding-cn",
            &["ZAI_CODING_CN_API_KEY"],
            Some("https://open.bigmodel.cn/api/coding/paas/v4"),
            &[],
        ),
    ]
}

/// Generated defaults for configuration surfaces, including whether the provider owns OAuth.
pub fn provider_defaults_of(provider: &PiAiCatalogProvider) -> Value {
    if let Some(data) = provider_data()
        .into_iter()
        .find(|data| data.id == provider.id)
    {
        let mut object = Map::new();
        if let Some(url) = data.default_base_url {
            object.insert("defaultBaseURL".into(), Value::String(url));
        }
        if let Some(base_url_env) = data.base_url_env {
            object.insert(
                "baseURLEnv".into(),
                Value::Array(base_url_env.into_iter().map(Value::String).collect()),
            );
        }
        object.insert(
            "nativeAuth".into(),
            serde_json::json!({ "env": data.env, "oauth": provider.has_oauth }),
        );
        return Value::Object(object);
    }
    match &provider.base_url {
        Some(base_url) if !base_url.contains('{') => {
            serde_json::json!({"defaultBaseURL": base_url})
        }
        _ => serde_json::json!({}),
    }
}
