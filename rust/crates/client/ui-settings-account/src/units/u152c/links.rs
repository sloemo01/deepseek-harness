//! Safe external URLs and Platform client metadata.

use dsh_prelude::{
    anyhow::{Result, anyhow},
    chrono::Local,
};
use dsh_ui_prelude::{Appearance, gpui::http_client::Url};

use super::AccountClientMetadata;

pub fn client_metadata(locale: &str, version: Option<&str>) -> Result<AccountClientMetadata> {
    let version = version
        .filter(|version| !version.is_empty())
        .ok_or_else(|| anyhow!("account: this client build carries no DSH_CLIENT_VERSION"))?;
    Ok(AccountClientMetadata {
        version: version.into(),
        locale: locale.into(),
        timezone_offset_seconds: Local::now().offset().local_minus_utc() / 60 * 60,
    })
}

pub fn authorize_url_with_theme(authorize_url: &str, appearance: Appearance) -> Result<String> {
    let mut url = Url::parse(authorize_url)?;
    let mut query = query(&url);
    set(
        &mut query,
        "theme",
        if appearance.is_dark() {
            "dark"
        } else {
            "light"
        },
    );
    write_query(&mut url, query);
    Ok(url.into())
}

pub const CONTACT_CONFIG_KEY: &str = "__DSH_CONTACT_CONFIG__";
pub const CONTACT_FORM_URL: &str = "https://trtgsjkv6r.feishu.cn/share/base/form/shrcnlCoGElW7MQznGy9r3YYXcg?hide_uid=1&hide_device_info=1&hide_harness_version=1";

#[derive(Clone, Debug, dsh_prelude::serde::Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase", default)]
pub struct ContactConfig {
    pub contact_form_url: String,
    pub contact_source: String,
}

impl Default for ContactConfig {
    fn default() -> Self {
        Self {
            contact_form_url: CONTACT_FORM_URL.into(),
            contact_source: String::new(),
        }
    }
}

/// Sample the safe identity and screen before requesting the optional native device facts.
pub struct ContactContext<'a> {
    pub uid: Option<&'a str>,
    pub version: Option<&'a str>,
    pub device_info: &'a str,
    pub width: f64,
    pub height: f64,
    pub pixel_ratio: f64,
}

pub fn contact_url(config: &ContactConfig, context: ContactContext<'_>) -> Result<String> {
    let authority = config
        .contact_form_url
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
        .map(|(a, _)| a);
    if !authority
        .is_some_and(|authority| !authority.is_empty() && !authority.contains(char::is_whitespace))
    {
        return Err(anyhow!("invalid HTTPS contact form URL"));
    }
    let mut url = Url::parse(&config.contact_form_url)?;
    let ratio = if context.pixel_ratio.is_finite() {
        context.pixel_ratio
    } else {
        1.
    };
    let round = |size: f64| (size * ratio + 0.5).floor();
    let (width, height) = (round(context.width), round(context.height));
    let mut device = context.device_info.to_owned();
    if width > 0. && height > 0. {
        if !device.is_empty() {
            device.push_str("; ");
        }
        device.push_str(&format!("screen_resolution={width}x{height}"));
    }
    let mut query = query(&url);
    for (key, value) in [
        ("uid", context.uid.unwrap_or_default()),
        ("source", &config.contact_source),
        ("harness_version", context.version.unwrap_or_default()),
        ("device_info", &device),
    ] {
        set(&mut query, &format!("hide_{key}"), "1");
        let prefill = format!("prefill_{key}");
        query.retain(|(key, _)| *key != prefill);
        if !value.is_empty() {
            query.push((prefill, value.into()));
        }
    }
    for key in [
        "os_version",
        "device_brand",
        "app_locale",
        "screen_resolution",
        "app_version",
        "device_model",
    ] {
        query.retain(|(entry, _)| {
            *entry != format!("prefill_{key}") && *entry != format!("hide_{key}")
        });
    }
    write_query(&mut url, query);
    Ok(url.into())
}

fn query(url: &Url) -> Vec<(String, String)> {
    url.query_pairs().into_owned().collect()
}

fn set(query: &mut Vec<(String, String)>, key: &str, value: &str) {
    let mut replaced = false;
    query.retain_mut(|(existing, current)| {
        if existing != key {
            return true;
        }
        if replaced {
            return false;
        }
        replaced = true;
        *current = value.into();
        true
    });
    if !replaced {
        query.push((key.into(), value.into()));
    }
}

fn write_query(url: &mut Url, query: Vec<(String, String)>) {
    url.query_pairs_mut().clear().extend_pairs(query);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_theme_once_in_place() {
        let themed = authorize_url_with_theme(
            "https://example.com/?a=1&theme=light&theme=light&z=2#anchor",
            Appearance::Dark,
        )
        .unwrap();
        assert_eq!(themed, "https://example.com/?a=1&theme=dark&z=2#anchor");
    }

    #[test]
    fn contact_preserves_form_options_and_encodes_sampled_environment() {
        let config = ContactConfig {
            contact_form_url: "https://example.com/form/?campaign=1&prefill_device_model=stale"
                .into(),
            contact_source: "a&b=c".into(),
        };
        let result = contact_url(
            &config,
            ContactContext {
                uid: Some("u+1"),
                version: None,
                device_info: "native",
                width: 801.,
                height: 601.,
                pixel_ratio: 1.25,
            },
        )
        .unwrap();
        assert!(result.contains("campaign=1"));
        assert!(result.contains("prefill_uid=u%2B1"));
        assert!(result.contains("prefill_source=a%26b%3Dc"));
        assert!(result.contains("prefill_device_info=native%3B+screen_resolution%3D1001x751"));
        assert!(!result.contains("device_model"));
        assert!(!result.contains("prefill_harness_version"));
    }
}
