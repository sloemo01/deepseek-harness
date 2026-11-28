//! `dsh --profile web` command grammar and validation.

use std::net::IpAddr;

use crate::units::u099c::public_url::parse_public_url;

/// Stable Cordis plugin name.
pub const PLUGIN_NAME: &str = "web-startup";
/// Service ordinary rows consume before reading lazy configuration.
pub const WEB_STARTUP_SERVICE: &str = "webStartup";

/// Server certificate chain and unencrypted private key supplied together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsConfig {
    pub cert_file: String,
    pub key_file: String,
}

/// Immutable values published as `webStartup`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebStartupValues {
    pub open_browser: bool,
    pub host: Option<String>,
    pub port: Option<u64>,
    pub public_url: Option<String>,
    pub trusted_hosts: Vec<String>,
    pub tls: Option<TlsConfig>,
}

/// Command usage failure, without Commander's `error:` prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebStartupError {
    pub message: String,
    pub exit_code: i32,
}

impl WebStartupError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            exit_code: 1,
        }
    }
}

impl std::fmt::Display for WebStartupError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}
impl std::error::Error for WebStartupError {}

fn is_zero_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(value) => value.octets() == [0, 0, 0, 0],
        IpAddr::V6(value) => {
            value.segments() == [0; 8]
                || value
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.octets() == [0, 0, 0, 0])
        }
    }
}

/// Whether a bind host requests every interface at once. Zone identifiers are
/// interface selectors rather than address text and are ignored for parsing.
pub fn is_wildcard_host(host: &str) -> bool {
    let without_zone = host.split('%').next().unwrap_or(host);
    without_zone.parse::<IpAddr>().is_ok_and(is_zero_ip)
}

fn take_value(
    argv: &[String],
    index: &mut usize,
    spelling: &'static str,
) -> Result<String, WebStartupError> {
    *index += 1;
    if *index >= argv.len() || argv[*index].starts_with('-') {
        return Err(WebStartupError::usage(format!(
            "option '{spelling}' argument missing"
        )));
    }
    Ok(argv[*index].clone())
}

/// Parse the browser-surface startup flag family.
pub fn parse_web_args(argv: &[String]) -> Result<WebStartupValues, WebStartupError> {
    let mut host = None;
    let mut open_browser = true;
    let mut port_text = None;
    let mut public_url = None;
    let mut trusted_hosts = Vec::new();
    let mut tls_cert = None;
    let mut tls_key = None;
    let mut index = 0;
    while index < argv.len() {
        match argv[index].as_str() {
            "-h" | "--help" => {
                return Err(WebStartupError {
                    message: web_help(),
                    exit_code: 0,
                });
            }
            "--host" => host = Some(take_value(argv, &mut index, "--host <host>")?),
            "--no-open" => open_browser = false,
            "--port" => port_text = Some(take_value(argv, &mut index, "--port <port>")?),
            "--public-url" => {
                public_url = Some(take_value(argv, &mut index, "--public-url <url>")?)
            }
            "--tls-cert" => tls_cert = Some(take_value(argv, &mut index, "--tls-cert <file>")?),
            "--tls-key" => tls_key = Some(take_value(argv, &mut index, "--tls-key <file>")?),
            "--trusted-host" => {
                index += 1;
                let start = index;
                while index < argv.len() && !argv[index].starts_with('-') {
                    trusted_hosts.push(argv[index].clone());
                    index += 1;
                }
                if start == index {
                    return Err(WebStartupError::usage(
                        "option '--trusted-host <authority...>' argument missing",
                    ));
                }
                index -= 1;
            }
            unknown if unknown.starts_with('-') => {
                return Err(WebStartupError::usage(format!(
                    "unknown option '{unknown}'"
                )));
            }
            positional => {
                return Err(WebStartupError::usage(format!(
                    "too many arguments. Expected 0 arguments but got '{positional}'"
                )));
            }
        }
        index += 1;
    }

    if let Some(host) = &host {
        if is_wildcard_host(host) {
            return Err(WebStartupError::usage(format!(
                "--host {host} is an unspecified (wildcard) address, which is not supported: binding every interface would expose remote code execution to the network; bind one concrete IPv4 or IPv6 address instead"
            )));
        }
    }
    let port = match port_text {
        None => None,
        Some(text) => {
            if !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(WebStartupError::usage(format!(
                    "--port must be a number, got {}",
                    dsh_prelude::serde_json::to_string(&text).unwrap_or_else(|_| text.clone())
                )));
            }
            let parsed = text.parse::<u64>().map_err(|_| {
                WebStartupError::usage(format!("--port must be a number, got {text:?}"))
            })?;
            Some(parsed)
        }
    };
    let tls = match (tls_cert, tls_key) {
        (Some(cert_file), Some(key_file)) => Some(TlsConfig {
            cert_file,
            key_file,
        }),
        (None, None) => None,
        _ => {
            return Err(WebStartupError::usage(
                "--tls-cert and --tls-key must be supplied together",
            ));
        }
    };
    if let Some(value) = &public_url {
        parse_public_url(value, "--public-url").map_err(WebStartupError::usage)?;
    }
    Ok(WebStartupValues {
        open_browser,
        host,
        port,
        public_url,
        trusted_hosts,
        tls,
    })
}

/// Exact user-facing help copy of the web startup command.
pub fn web_help() -> String {
    "Usage: dsh --profile web [options]\n\n\
Serve the DeepSeek Harness browser UI.\n\n\
Options:\n\
  -h, --help                     show this help\n\
  --host <host>                  bind address: one concrete IPv4 or IPv6 literal of a local interface; wildcard addresses are rejected\n\
  --no-open                      do not open the Web UI in the default browser\n\
  --port <port>                  listen port; pass 0 to let the OS pick a free one\n\
  --public-url <url>             advertise this HTTP(S) root in the printed, opened, runtime-context, and DSH_WEB_URL forms; grants no trust\n\
  --trusted-host <authority...>  extra authority the /api browser-trust fence accepts (host or host:port; repeatable)\n\
  --tls-cert <file>              PEM server certificate chain; requires --tls-key\n\
  --tls-key <file>               unencrypted PEM private key; requires --tls-cert\n\n\
Examples:\n\
  dsh --profile web                          serve on the composed host and port\n\
  dsh --profile web --no-open                serve without opening a browser\n\
  dsh --profile web --port 8080              serve on another port\n\
  dsh --profile web --host 10.0.0.7          bind one local interface address\n\
  dsh --profile web --public-url https://app.example/ui/ --trusted-host app.example\n\
                                             advertise a prefix-stripping HTTPS proxy entry and admit its authority\n\
  dsh --profile web --tls-cert ./server-chain.pem --tls-key ./server-key.pem\n\
                                             serve HTTPS with an existing certificate and key\n"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn wildcard_addresses_are_rejected() {
        assert!(is_wildcard_host("0.0.0.0"));
        assert!(is_wildcard_host("::"));
        assert!(is_wildcard_host("::ffff:0.0.0.0"));
        assert!(!is_wildcard_host("127.0.0.1"));
    }

    #[test]
    fn variadic_trusted_hosts_preserve_order() {
        let parsed = parse_web_args(&strings(&[
            "--trusted-host",
            "a.example",
            "b.example:8443",
            "--no-open",
        ]))
        .unwrap();
        assert_eq!(parsed.trusted_hosts, ["a.example", "b.example:8443"]);
        assert!(!parsed.open_browser);
    }

    #[test]
    fn tls_files_must_be_paired() {
        let error = parse_web_args(&strings(&["--tls-cert", "cert.pem"])).unwrap_err();
        assert!(error.message.contains("supplied together"));
    }
}
