//! Native Stagehand browser operation contracts, validation, and result projection.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagehandModelConfig {
    pub model_name: String,
    pub api_key: String,
    pub headers: Option<std::collections::BTreeMap<String, String>>,
}
impl StagehandModelConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.model_name.trim().is_empty() {
            return Err("Stagehand requires a modelName".into());
        }
        if self.api_key.trim().is_empty() {
            return Err("Stagehand requires a nonblank model API key".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeBrowserConfig {
    pub model: StagehandModelConfig,
    pub mode: NativeBrowserMode,
    pub cdp_endpoint: Option<String>,
    pub executable_path: Option<String>,
    pub headless: bool,
    pub operation_timeout_ms: u64,
    pub shutdown_grace_ms: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NativeBrowserMode {
    Launch,
    Attach,
}
impl NativeBrowserConfig {
    pub fn validate(&self) -> Result<(), String> {
        self.model.validate()?;
        if self.operation_timeout_ms == 0 || self.shutdown_grace_ms == 0 {
            return Err("browser timeouts must be positive".into());
        }
        if self.mode == NativeBrowserMode::Attach
            && self.cdp_endpoint.as_deref().is_none_or(str::is_empty)
        {
            return Err("attach mode requires cdpEndpoint".into());
        }
        if let Some(url) = &self.cdp_endpoint {
            if !(url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("ws://")
                || url.starts_with("wss://"))
            {
                return Err("cdpEndpoint must be an HTTP(S) or WS(S) URL".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum BrowserOperation {
    Navigate {
        page_id: Option<String>,
        url: String,
    },
    Tabs {
        action: TabAction,
        page_id: Option<String>,
        url: Option<String>,
    },
    Screenshot {
        page_id: Option<String>,
        full_page: bool,
    },
    Act {
        page_id: Option<String>,
        instruction: String,
    },
    Observe {
        page_id: Option<String>,
        instruction: String,
    },
    Extract {
        page_id: Option<String>,
        instruction: String,
        schema: Option<Value>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabAction {
    List,
    New,
    Select,
    Close,
}

fn valid_page(page: &Option<String>) -> bool {
    page.as_ref().is_none_or(|p| !p.is_empty())
}
fn valid_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

pub fn validate_browser_operation(value: &Value) -> Result<BrowserOperation, String> {
    let op: BrowserOperation = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid browser operation: {e}"))?;
    match &op {
        BrowserOperation::Navigate { page_id, url } if !valid_page(page_id) || !valid_url(url) => {
            Err("navigate requires an absolute HTTP(S) url and nonempty pageId".into())
        }
        BrowserOperation::Tabs {
            action,
            page_id,
            url,
        } => {
            if !valid_page(page_id) {
                return Err("pageId must be nonempty".into());
            }
            match action {
                TabAction::List if page_id.is_some() || url.is_some() => {
                    Err("tabs list accepts no pageId or url".into())
                }
                TabAction::New if url.as_deref().is_some_and(|u| !valid_url(u)) => {
                    Err("tabs new url must be HTTP(S)".into())
                }
                TabAction::Select | TabAction::Close if page_id.is_none() => {
                    Err("tabs select/close requires pageId".into())
                }
                TabAction::New if page_id.is_some() => Err("tabs new accepts no pageId".into()),
                _ => Ok(op.clone()),
            }
        }
        BrowserOperation::Screenshot { page_id, .. } if !valid_page(page_id) => {
            Err("pageId must be nonempty".into())
        }
        BrowserOperation::Act {
            page_id,
            instruction,
        }
        | BrowserOperation::Observe {
            page_id,
            instruction,
        }
        | BrowserOperation::Extract {
            page_id,
            instruction,
            ..
        } if !valid_page(page_id) || instruction.is_empty() => {
            Err("instruction must be nonempty and pageId must be nonempty".into())
        }
        _ => Ok(op),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeTab {
    pub page_id: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativePageIdentity {
    pub page_id: String,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeBrowserContent {
    Text(String),
    ImagePngBase64(String),
}

pub fn navigate_result(page: NativePageIdentity) -> NativeBrowserContent {
    NativeBrowserContent::Text(serde_json::to_string(&page).expect("page result serializes"))
}
pub fn screenshot_result(page_id: &str, png: &[u8]) -> Vec<NativeBrowserContent> {
    vec![
        NativeBrowserContent::Text(format!("Screenshot of tab {page_id}.")),
        NativeBrowserContent::ImagePngBase64(base64_encode(png)),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagehandErrorCode {
    StagehandActFailed,
    StagehandExtractFailed,
    StagehandObserveFailed,
    StagehandUnavailable,
}
impl StagehandErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StagehandActFailed => "STAGEHAND_ACT_FAILED",
            Self::StagehandExtractFailed => "STAGEHAND_EXTRACT_FAILED",
            Self::StagehandObserveFailed => "STAGEHAND_OBSERVE_FAILED",
            Self::StagehandUnavailable => "STAGEHAND_UNAVAILABLE",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_tab_close() {
        let v = serde_json::json!({"method":"tabs","action":"close"});
        assert!(validate_browser_operation(&v).is_err());
    }
}

pub fn base64_encode(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(A[((n >> 18) & 63) as usize] as char);
        out.push(A[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            A[((n >> 6) & 63) as usize] as char
        } else {
            61 as char
        });
        out.push(if chunk.len() > 2 {
            A[(n & 63) as usize] as char
        } else {
            61 as char
        })
    }
    out
}
