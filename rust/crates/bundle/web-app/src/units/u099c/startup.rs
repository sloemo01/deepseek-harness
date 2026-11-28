use dsh_boot_cmdline::units::u100a::{self as cmdline, Parse};
use dsh_cordis::{Context, Plugin, js_bridge::JsServiceValue};
use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use dsh_vendor_loader::units::u101b::{NativeFactory, Registry};
use std::{
    io::{self, Write},
    net::{IpAddr, Ipv4Addr},
    sync::Arc,
};
use url::Url;

pub const WEB_STARTUP_SERVICE: &str = "webStartup";
const WEB_STARTUP_PLUGIN: &str = "@deepseek-ai/dsh-web-app/startup";

const HELP: &str = "Usage: dsh --profile web [options]

Options:
  --host <host>                  bind one concrete interface address
  --no-open                      do not open an application window
  --port <port>                  listen port, or 0 for an OS-assigned port
  --public-url <url>             advertise an HTTP(S) root
  --trusted-host <authority...>  allow additional API authorities (repeatable)
  --tls-cert <file>              PEM certificate chain
  --tls-key <file>               unencrypted PEM private key
  -h, --help                     show this help
";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WebStartup {
    #[serde(rename = "openBrowser")]
    pub open_application: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    pub trusted_hosts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls: Option<Tls>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Tls {
    pub cert_file: String,
    pub key_file: String,
}

/// Parse an advertised root independently of host trust or listener admission.
pub fn parse_public_url(value: &str, label: &str) -> Result<Url> {
    ensure!(
        !value.bytes().any(|byte| byte <= b' ' || byte == 0x7f),
        "{label} must not contain ASCII whitespace or control characters"
    );
    let authority = value
        .split_once("://")
        .filter(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        })
        .ok_or_else(|| {
            anyhow!(
                "{label} must be an absolute http or https URL of the form http(s)://host[/prefix]"
            )
        })?
        .1;
    ensure!(
        !value.contains(['?', '#']),
        "{label} must not include a query or fragment (? or #)"
    );
    let authority = authority.split(['/', '\\']).next().unwrap_or_default();
    ensure!(
        !authority.is_empty(),
        "{label} must name a host after http:// or https://"
    );
    ensure!(
        !authority.contains('@'),
        "{label} must not include credentials (a username or password before @, including an empty user)"
    );
    let mut url =
        Url::parse(value).map_err(|_| anyhow!("{label} must be an absolute http or https URL"))?;
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

fn wildcard(value: &str) -> bool {
    let literal = value
        .strip_prefix('[')
        .and_then(|stripped| stripped.strip_suffix(']'))
        .unwrap_or(value);
    literal.parse::<IpAddr>().is_ok_and(|ip| {
        ip.is_unspecified() || matches!(ip, IpAddr::V6(ipv6) if ipv6.to_ipv4_mapped() == Some(Ipv4Addr::UNSPECIFIED))
    })
}

fn parse_options(args: &[String]) -> Result<Parse<WebStartup>> {
    let mut web = WebStartup {
        open_application: true,
        host: None,
        port: None,
        public_url: None,
        trusted_hosts: Vec::new(),
        tls: None,
    };
    let mut cert = None;
    let mut key = None;
    let mut args = args.iter().map(String::as_str).peekable();
    while let Some(argument) = args.next() {
        let (flag, inline) = argument
            .split_once('=')
            .map_or((argument, None), |(flag, value)| (flag, Some(value)));
        let mut value = || {
            inline
                .or_else(|| args.next())
                .ok_or_else(|| anyhow!("option '{flag}' argument missing"))
        };
        match flag {
            "-h" | "--help" if inline.is_none() => {
                return Ok(Parse::Exit {
                    code: 0,
                    stdout: HELP.to_owned(),
                    stderr: String::new(),
                });
            }
            "--no-open" if inline.is_none() => web.open_application = false,
            "--host" => {
                let address = value()?;
                ensure!(
                    !wildcard(address),
                    "--host {address} is an unspecified (wildcard) address; bind one concrete IPv4 or IPv6 address instead"
                );
                web.host = Some(address.to_owned());
            }
            "--port" => {
                let port = value()?;
                ensure!(
                    !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()),
                    "--port must be a number, got {port:?}"
                );
                web.port = Some(
                    port.parse()
                        .map_err(|_| anyhow!("--port is outside the supported numeric range"))?,
                );
            }
            "--public-url" => {
                let address = value()?;
                parse_public_url(address, "--public-url")?;
                web.public_url = Some(address.to_owned());
            }
            "--trusted-host" => {
                web.trusted_hosts.push(value()?.to_owned());
                while args
                    .peek()
                    .is_some_and(|authority| !authority.starts_with('-'))
                {
                    web.trusted_hosts
                        .push(args.next().expect("peeked authority").to_owned());
                }
            }
            "--tls-cert" => cert = Some(value()?.to_owned()),
            "--tls-key" => key = Some(value()?.to_owned()),
            "--" if args.peek().is_none() => break,
            flag if flag.starts_with('-') => bail!("unknown option '{argument}'"),
            _ => bail!("unexpected argument {argument:?}"),
        }
    }
    web.tls = match (cert, key) {
        (None, None) => None,
        (Some(cert_file), Some(key_file)) => Some(Tls {
            cert_file,
            key_file,
        }),
        _ => bail!("--tls-cert and --tls-key must be supplied together"),
    };
    Ok(Parse::Run(web))
}

pub fn startup_values(ctx: &Context) -> Result<Option<WebStartup>> {
    ctx.get::<JsServiceValue>(WEB_STARTUP_SERVICE)
        .map(|stored| serde_json::from_value(stored.0.clone()).map_err(Into::into))
        .transpose()
}

struct StartupPlugin;

#[async_trait]
impl Plugin for StartupPlugin {
    fn name(&self) -> &'static str {
        "web-startup"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        let values = cmdline::parse(
            ctx,
            "dsh --profile web",
            |args| {
                Ok(parse_options(args).unwrap_or_else(|error| Parse::Exit {
                    code: 1,
                    stdout: String::new(),
                    stderr: format!("error: {error}\n"),
                }))
            },
            |stdout, stderr| {
                io::stdout().lock().write_all(stdout.as_bytes())?;
                io::stderr().lock().write_all(stderr.as_bytes())?;
                Ok(())
            },
        )?;
        if let Some(values) = values {
            let snapshot = JsServiceValue(serde_json::to_value(values)?);
            ctx.provide(WEB_STARTUP_SERVICE, Arc::new(snapshot))?;
        }
        Ok(())
    }
}

struct Factory([String; 1]);

impl NativeFactory for Factory {
    fn required_services(&self) -> &[String] {
        &self.0
    }

    fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
        Ok(Arc::new(StartupPlugin))
    }
}

pub fn register_web_startup(registry: &mut Registry) {
    registry.register_default(
        WEB_STARTUP_PLUGIN,
        Arc::new(Factory(["cmdlineArgs".into()])),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use cmdline::{AppExit, Launcher};
    use dsh_cordis::js_bridge::{DisabledJsBridge, EvalScope};
    use dsh_prelude::{serde_json::json, tokio};
    use dsh_vendor_loader::units::u101b::activate_with;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn public_url_never_grants_host_admission() {
        let input = args(&[
            "--public-url",
            "https://app.example/agency",
            "--trusted-host",
            "api.example",
            "local.example:8080",
            "--no-open",
        ]);
        let Parse::Run(values) = parse_options(&input).unwrap() else {
            panic!("expected startup values");
        };
        assert_eq!(values.trusted_hosts, ["api.example", "local.example:8080"]);
        assert_eq!(
            parse_public_url(values.public_url.as_deref().unwrap(), "publicUrl")
                .unwrap()
                .as_str(),
            "https://app.example/agency/"
        );
        assert!(!values.open_application);
        assert!(parse_public_url("https://@app.example/", "publicUrl").is_err());
        assert!(parse_public_url("https:///app.example/", "publicUrl").is_err());
    }

    #[test]
    fn rejects_wildcards_and_incomplete_tls() {
        assert!(parse_options(&args(&["--host", "::ffff:0.0.0.0"])).is_err());
        assert!(parse_options(&args(&["--tls-cert", "server.pem"])).is_err());
    }

    #[tokio::test]
    async fn profile_row_publishes_startup_values_before_consumers_mount() {
        let launcher = Launcher {
            args: args(&["--port", "0", "--trusted-host", "lab.example"]),
            exit: Arc::new(AppExit(Arc::new(|_| {
                panic!("valid arguments requested exit")
            }))),
            ready: None,
        };
        let mut registry = Registry::default();
        register_web_startup(&mut registry);
        let booted = activate_with(
            vec![json!({ "id": "web-startup", "name": WEB_STARTUP_PLUGIN })],
            &registry,
            Arc::new(DisabledJsBridge::default()),
            EvalScope::default(),
            &["web-startup".to_owned()],
            &[&launcher],
        )
        .await
        .unwrap();
        let snapshot = booted
            .runtime
            .get::<JsServiceValue>(WEB_STARTUP_SERVICE)
            .unwrap();
        assert_eq!(
            snapshot.0,
            json!({
                "openBrowser": true,
                "port": 0,
                "trustedHosts": ["lab.example"]
            })
        );
        booted.runtime.shutdown().await;
    }
}

#[path = "args.rs"]
pub mod args;

pub use args::{
    PLUGIN_NAME, TlsConfig, WebStartupError, WebStartupValues, is_wildcard_host, parse_web_args,
    web_help,
};
