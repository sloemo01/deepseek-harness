//! Shared DeepSeek Messages API endpoint policy.

pub const MESSAGES_FILES_BETA: &str = "files-api-2025-04-14";
pub const MESSAGES_TOOL_CHANGES_BETA: &str = "mid-conversation-tool-changes-2026-07-01";

/// Resolve the API root without duplicating an explicit provider version path.
pub fn messages_api_root(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if url::Url::parse(base)
        .expect("validated DeepSeek baseURL must be a URL")
        .path()
        .ends_with("/v1")
    {
        base.to_owned()
    } else {
        format!("{base}/v1")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_api_root_once() {
        assert_eq!(
            messages_api_root("https://api.example.com"),
            "https://api.example.com/v1"
        );
        assert_eq!(
            messages_api_root("https://api.example.com/custom/"),
            "https://api.example.com/custom/v1"
        );
        assert_eq!(
            messages_api_root("https://api.example.com/v1/"),
            "https://api.example.com/v1"
        );
    }
}
