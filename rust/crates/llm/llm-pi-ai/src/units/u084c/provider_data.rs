//! Generated pi-ai provider endpoint and environment metadata.

use serde::{Deserialize, Serialize};

use dsh_llm_llm::units::u085a::LlmNativeAuth;

use super::pi::PiProvider;

/// Catalog endpoint and environment names; no credentials are evaluated here.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderData {
    pub env: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "defaultBaseURL")]
    pub default_base_url: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURLEnv")]
    pub base_url_env: Option<Vec<&'static str>>,
}

fn data(
    env: &[&'static str],
    default_base_url: Option<&'static str>,
    base_url_env: &[&'static str],
) -> ProviderData {
    ProviderData {
        env: env.to_vec(),
        default_base_url,
        base_url_env: (!base_url_env.is_empty()).then(|| base_url_env.to_vec()),
    }
}

/// Exact generated provider table from `provider-data.generated.ts`.
pub fn provider_data(provider: &str) -> Option<ProviderData> {
    Some(match provider {
        "amazon-bedrock" => data(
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
        "ant-ling" => data(
            &["ANT_LING_API_KEY"],
            Some("https://api.ant-ling.com/v1"),
            &[],
        ),
        "anthropic" => data(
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
        "azure" => data(
            &["AZURE_OPENAI_API_KEY"],
            None,
            &["AZURE_OPENAI_BASE_URL", "AZURE_OPENAI_RESOURCE_NAME"],
        ),
        "baseten" => data(
            &["BASETEN_API_KEY"],
            Some("https://inference.baseten.co/v1"),
            &[],
        ),
        "cerebras" => data(
            &["CEREBRAS_API_KEY"],
            Some("https://api.cerebras.ai/v1"),
            &[],
        ),
        "cloudflare-ai-gateway" => data(
            &[
                "CLOUDFLARE_API_KEY",
                "CLOUDFLARE_ACCOUNT_ID",
                "CLOUDFLARE_GATEWAY_ID",
            ],
            None,
            &["CLOUDFLARE_ACCOUNT_ID", "CLOUDFLARE_GATEWAY_ID"],
        ),
        "cloudflare-workers-ai" => data(
            &["CLOUDFLARE_API_KEY", "CLOUDFLARE_ACCOUNT_ID"],
            None,
            &["CLOUDFLARE_ACCOUNT_ID"],
        ),
        "deepseek" => data(&["DEEPSEEK_API_KEY"], Some("https://api.deepseek.com"), &[]),
        "fireworks" => data(
            &["FIREWORKS_API_KEY"],
            Some("https://api.fireworks.ai/inference"),
            &[],
        ),
        "github-copilot" => data(
            &["COPILOT_GITHUB_TOKEN"],
            Some("https://api.individual.githubcopilot.com"),
            &[],
        ),
        "google" => data(
            &["GEMINI_API_KEY"],
            Some("https://generativelanguage.googleapis.com/v1beta"),
            &[],
        ),
        "google-vertex" => data(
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
        "groq" => data(
            &["GROQ_API_KEY"],
            Some("https://api.groq.com/openai/v1"),
            &[],
        ),
        "huggingface" => data(&["HF_TOKEN"], Some("https://router.huggingface.co/v1"), &[]),
        "kimi-coding" => data(
            &["KIMI_API_KEY"],
            Some("https://api.kimi.com/coding/v1"),
            &[],
        ),
        "meta" => data(&["META_API_KEY"], Some("https://api.meta.ai/v1"), &[]),
        "minimax" => data(
            &["MINIMAX_API_KEY"],
            Some("https://api.minimax.io/anthropic"),
            &[],
        ),
        "minimax-cn" => data(
            &["MINIMAX_CN_API_KEY"],
            Some("https://api.minimaxi.com/anthropic"),
            &[],
        ),
        "mistral" => data(&["MISTRAL_API_KEY"], Some("https://api.mistral.ai"), &[]),
        "moonshotai" => data(
            &["MOONSHOT_API_KEY"],
            Some("https://api.moonshot.ai/v1"),
            &[],
        ),
        "moonshotai-cn" => data(
            &["MOONSHOT_API_KEY"],
            Some("https://api.moonshot.cn/v1"),
            &[],
        ),
        "nvidia" => data(
            &["NVIDIA_API_KEY"],
            Some("https://integrate.api.nvidia.com/v1"),
            &[],
        ),
        "openai" => data(&["OPENAI_API_KEY"], Some("https://api.openai.com/v1"), &[]),
        "openai-codex" => data(&[], Some("https://chatgpt.com/backend-api"), &[]),
        "opencode" => data(&["OPENCODE_API_KEY"], None, &[]),
        "opencode-go" => data(&["OPENCODE_API_KEY"], None, &[]),
        "openrouter" => data(
            &["OPENROUTER_API_KEY"],
            Some("https://openrouter.ai/api/v1"),
            &[],
        ),
        "qwen-token-plan" => data(
            &["QWEN_TOKEN_PLAN_API_KEY"],
            Some("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"),
            &[],
        ),
        "qwen-token-plan-cn" => data(
            &["QWEN_TOKEN_PLAN_CN_API_KEY"],
            Some("https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1"),
            &[],
        ),
        "qwen-token-plan-individual" => data(
            &["QWEN_TOKEN_PLAN_API_KEY"],
            Some("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"),
            &[],
        ),
        "radius" => data(&["RADIUS_API_KEY"], Some("https://radius.pi.dev/v1"), &[]),
        "together" => data(
            &["TOGETHER_API_KEY"],
            Some("https://api.together.ai/v1"),
            &[],
        ),
        "typesafe" => data(&["TYPESAFE_API_KEY"], None, &[]),
        "vercel-ai-gateway" => data(
            &["AI_GATEWAY_API_KEY"],
            Some("https://ai-gateway.vercel.sh"),
            &[],
        ),
        "xai" => data(&["XAI_API_KEY"], Some("https://api.x.ai/v1"), &[]),
        "xiaomi" => data(
            &["XIAOMI_API_KEY"],
            Some("https://api.xiaomimimo.com/v1"),
            &[],
        ),
        "xiaomi-token-plan-ams" => data(
            &["XIAOMI_TOKEN_PLAN_AMS_API_KEY"],
            Some("https://token-plan-ams.xiaomimimo.com/v1"),
            &[],
        ),
        "xiaomi-token-plan-cn" => data(
            &["XIAOMI_TOKEN_PLAN_CN_API_KEY"],
            Some("https://token-plan-cn.xiaomimimo.com/v1"),
            &[],
        ),
        "xiaomi-token-plan-sgp" => data(
            &["XIAOMI_TOKEN_PLAN_SGP_API_KEY"],
            Some("https://token-plan-sgp.xiaomimimo.com/v1"),
            &[],
        ),
        "zai" => data(
            &["ZAI_API_KEY"],
            Some("https://api.z.ai/api/coding/paas/v4"),
            &[],
        ),
        "zai-coding-cn" => data(
            &["ZAI_CODING_CN_API_KEY"],
            Some("https://open.bigmodel.cn/api/coding/paas/v4"),
            &[],
        ),
        _ => return None,
    })
}

/// Generated display metadata for configuration surfaces. Newer unrecorded
/// pi-ai providers expose only their fixed public endpoint and receive no
/// guessed authentication metadata.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_auth: Option<LlmNativeAuth>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "defaultBaseURL")]
    pub default_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "baseURLEnv")]
    pub base_url_env: Option<Vec<String>>,
}

pub fn provider_defaults_of(provider: &PiProvider) -> ProviderDefaults {
    let Some(record) = provider_data(&provider.id) else {
        return ProviderDefaults {
            default_base_url: provider
                .base_url
                .as_ref()
                .filter(|url| !url.contains('{'))
                .cloned(),
            ..ProviderDefaults::default()
        };
    };
    ProviderDefaults {
        native_auth: Some(LlmNativeAuth {
            env: record.env.iter().map(|value| (*value).to_owned()).collect(),
            oauth: provider.has_oauth(),
        }),
        default_base_url: record.default_base_url.map(str::to_owned),
        base_url_env: record
            .base_url_env
            .map(|values| values.into_iter().map(str::to_owned).collect()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn generated_rows_match_public_metadata() {
        let provider = PiProvider {
            id: "openai".into(),
            name: "OpenAI".into(),
            base_url: Some("https://api.openai.com/v1".into()),
            auth: json!({"apiKey": {"name": "OpenAI API key"}}),
            models: vec![],
            implementation: None,
        };
        let defaults = provider_defaults_of(&provider);
        assert_eq!(
            defaults.default_base_url.as_deref(),
            Some("https://api.openai.com/v1")
        );
        assert_eq!(defaults.native_auth.unwrap().env, vec!["OPENAI_API_KEY"]);
    }

    #[test]
    fn unrecorded_provider_exposes_only_fixed_endpoint() {
        let provider = PiProvider {
            id: "future".into(),
            name: "Future".into(),
            base_url: Some("https://fixed.example/v1".into()),
            auth: json!({}),
            models: vec![],
            implementation: None,
        };
        let defaults = provider_defaults_of(&provider);
        assert_eq!(
            defaults.default_base_url.as_deref(),
            Some("https://fixed.example/v1")
        );
        assert!(defaults.native_auth.is_none());
    }
}
