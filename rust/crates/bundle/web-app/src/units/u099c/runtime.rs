//! Runtime policy for the browser-surface bundle.
//!
//! The actual static-file, shell-environment, Loader, and OS-browser services
//! belong to peer crates. This module owns the exact decisions and user-facing
//! text those integrations must apply.

use std::net::IpAddr;

/// Environment variable naming the advertised Web GUI URL.
pub const DSH_WEB_URL: &str = "DSH_WEB_URL";
/// Stable plugin name.
pub const PLUGIN_NAME: &str = "web-app";
/// Description exposed beside `DSH_WEB_URL` in shell runtime context.
pub const DSH_WEB_URL_DESCRIPTION: &str =
    "Advertised URL of the DeepSeek Harness Web GUI serving this session.";

/// Composed web-app configuration after startup overlays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAppConfig {
    pub open_browser: bool,
    pub print_url: bool,
    pub surface_context: bool,
    pub public_url: Option<String>,
}

impl Default for WebAppConfig {
    fn default() -> Self {
        Self {
            open_browser: true,
            print_url: true,
            surface_context: true,
            public_url: None,
        }
    }
}

/// Facts supplied by the owning web-server service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebServerFacts {
    pub host: String,
    pub protocol: String,
    pub origin: String,
}

fn parse_ip(host: &str) -> Option<IpAddr> {
    host.split('%').next().unwrap_or(host).parse().ok()
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(value) => value.is_loopback(),
        IpAddr::V6(value) => {
            value.is_loopback()
                || value
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| mapped.is_loopback())
        }
    }
}

/// Whether a bind host names local loopback, including IPv4-mapped forms.
pub fn is_loopback_host(host: &str) -> bool {
    parse_ip(host).is_some_and(is_loopback_ip)
}

/// URL spelling of a bind host. IPv6 literals need brackets. A zoned
/// non-loopback IPv6 interface has no URL representation and returns `None`.
pub fn bind_url_host(host: &str) -> Option<String> {
    let (address, zone) = match host.split_once('%') {
        Some((address, zone)) => (address, Some(zone)),
        None => (host, None),
    };
    let ip = address.parse::<IpAddr>().ok()?;
    if zone.is_some() && !is_loopback_ip(ip) {
        return None;
    }
    match ip {
        IpAddr::V4(value) => Some(value.to_string()),
        IpAddr::V6(value) => {
            if let Some(mapped) = value.to_ipv4_mapped() {
                Some(mapped.to_string())
            } else {
                Some(format!("[{value}]"))
            }
        }
    }
}

/// Validate the listener/publication combination exactly before the runtime
/// mounts. Returns the warning a plain-HTTP non-loopback bind must print.
pub fn validate_web_mount(
    config: &WebAppConfig,
    server: &WebServerFacts,
) -> Result<Option<String>, String> {
    if config.public_url.is_none() && bind_url_host(&server.host).is_none() {
        return Err(format!(
            "web-app: bind address {} carries an interface zone id, which no URL can express; pass --public-url with the root browsers actually reach it through",
            dsh_prelude::serde_json::to_string(&server.host)
                .unwrap_or_else(|_| server.host.clone())
        ));
    }
    if server.protocol == "http:" && !is_loopback_host(&server.host) {
        return Ok(Some(format!(
            "dsh web: listening on {} over plain HTTP; restrict this port to a trusted proxy or network",
            server.host
        )));
    }
    Ok(None)
}

/// Whether launch environment evidence means the process was reached through SSH.
///
/// The TypeScript launch-environment package reads connection variables from
/// the launch environment, not mutable shell state at request time.
pub fn launched_through_ssh<'a>(variables: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
    variables.into_iter().any(|(name, value)| {
        !value.is_empty() && matches!(name, "SSH_CONNECTION" | "SSH_CLIENT" | "SSH_TTY")
    })
}

/// Whether the default-browser handoff is enabled after SSH suppression.
pub fn should_handoff_browser(config: &WebAppConfig, ssh_launch: bool) -> bool {
    config.open_browser && !ssh_launch
}

/// The canonical advertised root.
pub fn advertised_url(config: &WebAppConfig, server_origin: &str) -> String {
    config
        .public_url
        .clone()
        .unwrap_or_else(|| server_origin.to_owned())
}

/// One URL row emitted by the web-server entry-url waterfall.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebEntryUrl {
    pub label: String,
    pub url: String,
    pub open: bool,
}

/// Startup lines in their user-visible order.
pub fn printed_entry_lines(entries: &[WebEntryUrl]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| format!("{}: {}", entry.label, entry.url))
        .collect()
}

/// Entry selected for the default browser, if any.
pub fn browser_entry(entries: &[WebEntryUrl]) -> Option<&WebEntryUrl> {
    entries.iter().find(|entry| entry.open)
}

/// Message printed before attempting the OS handoff.
pub fn opening_browser_line() -> &'static str {
    "dsh web: opening the default browser; pass --no-open to disable"
}

/// Redact a URL from an opener failure and render the manual-URL warning.
pub fn browser_handoff_warning(error: &str, entry_url: &str) -> String {
    let reason = error.replace(entry_url, "[login URL]");
    format!(
        "web-app: could not open the default browser because {reason}; use the dsh web URL printed at startup"
    )
}

/// Compute all startup effects for the settled tree. Returning data rather
/// than printing keeps the facade transport-independent; callers must print
/// lines in order and then invoke at most one browser handoff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupAnnouncement {
    pub printed_lines: Vec<String>,
    pub browser_url: Option<String>,
}

pub fn plan_startup_announcement(
    config: &WebAppConfig,
    entries: &[WebEntryUrl],
    ssh_launch: bool,
) -> StartupAnnouncement {
    let printed_lines = if config.print_url {
        printed_entry_lines(entries)
    } else {
        Vec::new()
    };
    let browser_url = if should_handoff_browser(config, ssh_launch) {
        browser_entry(entries).map(|entry| entry.url.clone())
    } else {
        None
    };
    StartupAnnouncement {
        printed_lines,
        browser_url,
    }
}

/// Shell-runtime registration descriptor for integrations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebRuntimeVariableRegistration {
    pub name: &'static str,
    pub variable: &'static str,
    pub description: &'static str,
    pub advertised_url: String,
}

pub fn runtime_variable_registration(
    config: &WebAppConfig,
    server_origin: &str,
) -> Option<WebRuntimeVariableRegistration> {
    config
        .surface_context
        .then(|| WebRuntimeVariableRegistration {
            name: "web-runtime",
            variable: DSH_WEB_URL,
            description: DSH_WEB_URL_DESCRIPTION,
            advertised_url: advertised_url(config, server_origin),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_loopback_plain_http_warns() {
        let warning = validate_web_mount(
            &WebAppConfig::default(),
            &WebServerFacts {
                host: "10.0.0.7".into(),
                protocol: "http:".into(),
                origin: "http://10.0.0.7:3000/".into(),
            },
        )
        .unwrap();
        assert!(warning.unwrap().contains("plain HTTP"));
    }

    #[test]
    fn zoned_non_loopback_requires_public_url() {
        let error = validate_web_mount(
            &WebAppConfig::default(),
            &WebServerFacts {
                host: "fe80::1%en0".into(),
                protocol: "http:".into(),
                origin: String::new(),
            },
        )
        .unwrap_err();
        assert!(error.contains("--public-url"));
    }

    #[test]
    fn opener_error_redacts_login_url() {
        let warning = browser_handoff_warning("cannot open http://x/token", "http://x/token");
        assert!(!warning.contains("http://x/token"));
        assert!(warning.contains("[login URL]"));
    }

    #[test]
    fn ssh_suppresses_browser_but_not_printing() {
        let entries = vec![WebEntryUrl {
            label: "dsh web".into(),
            url: "http://127.0.0.1/".into(),
            open: true,
        }];
        let plan = plan_startup_announcement(&WebAppConfig::default(), &entries, true);
        assert_eq!(plan.printed_lines, ["dsh web: http://127.0.0.1/"]);
        assert_eq!(plan.browser_url, None);
    }
}
