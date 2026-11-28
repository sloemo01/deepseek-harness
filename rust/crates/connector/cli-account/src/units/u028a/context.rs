//! Runtime context that tells the model the absolute path of an app plugin's CLI.

use std::fmt;
use std::path::Path;
use std::sync::Arc;

/// Node platform spelling used by the TypeScript host contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodePlatform {
    Win32,
    Darwin,
    Linux,
    Other(&'static str),
}

impl NodePlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Win32 => "win32",
            Self::Darwin => "darwin",
            Self::Linux => "linux",
            Self::Other(platform) => platform,
        }
    }

    pub fn host() -> Self {
        match std::env::consts::OS {
            "windows" => Self::Win32,
            "macos" => Self::Darwin,
            "linux" => Self::Linux,
            other => match other {
                "freebsd" => Self::Other("freebsd"),
                "openbsd" => Self::Other("openbsd"),
                "netbsd" => Self::Other("netbsd"),
                "aix" => Self::Other("aix"),
                "solaris" => Self::Other("sunos"),
                _ => Self::Other("linux"),
            },
        }
    }
}

impl fmt::Display for NodePlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What one app plugin states about its CLI.
#[derive(Clone)]
pub struct CliPathContext {
    /// Product name in the text, such as `Feishu`.
    pub product: String,
    /// Name the CLI's guides and skills run it by.
    pub program: String,
    /// Absolute path of the executable.
    pub executable: String,
    /// Whether the plugin's skill has scripts that run `program` by name.
    pub scripts: bool,
    /// Whether the executable is installed; absent means always ready.
    pub ready: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl fmt::Debug for CliPathContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliPathContext")
            .field("product", &self.product)
            .field("program", &self.program)
            .field("executable", &self.executable)
            .field("scripts", &self.scripts)
            .field("ready", &self.ready.as_ref().map(|_| "<callback>"))
            .finish()
    }
}

impl CliPathContext {
    pub fn new(
        product: impl Into<String>,
        program: impl Into<String>,
        executable: impl Into<String>,
    ) -> Self {
        Self {
            product: product.into(),
            program: program.into(),
            executable: executable.into(),
            scripts: false,
            ready: None,
        }
    }
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).expect("serializing a string cannot fail")
}

fn posix_dirname(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let bytes = path.as_bytes();
    let mut end = bytes.len();
    while end > 1 && bytes[end - 1] == b'/' {
        end -= 1;
    }
    let trimmed = &path[..end];
    let Some(last) = trimmed.rfind('/') else {
        return ".".to_string();
    };
    if last == 0 {
        return "/".to_string();
    }
    let mut root_end = last;
    while root_end > 0 && trimmed.as_bytes()[root_end - 1] == b'/' {
        root_end -= 1;
    }
    if root_end == 0 {
        "/".to_string()
    } else {
        trimmed[..root_end].to_string()
    }
}

fn win32_dirname(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let bytes = path.as_bytes();
    let is_sep = |byte: u8| byte == b'/' || byte == b'\\';
    let mut end = bytes.len();
    while end > 0 && is_sep(bytes[end - 1]) {
        end -= 1;
    }
    if end == 0 {
        return if bytes.len() >= 2 && is_sep(bytes[0]) && is_sep(bytes[1]) {
            "\\\\".to_string()
        } else {
            "\\".to_string()
        };
    }
    let trimmed = &path[..end];
    let Some(last) = trimmed.rfind(['/', '\\']) else {
        return if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
            trimmed[..2].to_string()
        } else {
            ".".to_string()
        };
    };
    if last == 0 {
        return "\\".to_string();
    }
    if last == 2 && trimmed.len() > 2 && trimmed.as_bytes()[1] == b':' {
        return trimmed[..3].to_string();
    }
    if last == 1 && trimmed.as_bytes()[1] == b':' {
        return trimmed[..2].to_string() + "\\";
    }
    let mut root_end = last;
    while root_end > 0 && is_sep(trimmed.as_bytes()[root_end - 1]) {
        root_end -= 1;
    }
    if root_end == 0 {
        "\\".to_string()
    } else if root_end == 1 && trimmed.as_bytes()[1] == b':' {
        trimmed[..2].to_string() + "\\"
    } else {
        trimmed[..root_end].to_string()
    }
}

/// A PowerShell single-quoted string, which expands nothing; an embedded quote is doubled.
pub fn pwsh_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Write the runtime-context text in the dialect of the shell shipped compositions
/// give the model on `platform`: PowerShell on Windows and a POSIX shell elsewhere.
pub fn cli_path_context_text(cli: &CliPathContext, platform: NodePlatform) -> String {
    let product = &cli.product;
    let program = &cli.program;
    let executable = &cli.executable;
    if platform == NodePlatform::Win32 {
        let mut lines = vec![format!(
            "{product} CLI: run `{program}` by its absolute path with the call operator, & {}; the bare name may resolve to another installation or to none.",
            pwsh_literal(executable)
        )];
        if cli.scripts {
            lines.push(format!(
                "Scripts in the {product} skill call `{program}` by name; start only the commands that run them with $env:PATH = {} + $env:PATH, and never run `{program}` by name yourself.",
                pwsh_literal(&format!("{};", win32_dirname(executable)))
            ));
        }
        return lines.join("\n");
    }
    let mut lines = vec![format!(
        "{product} CLI: run `{program}` by its absolute path {}; the bare name may resolve to another installation or to none.",
        json_string(executable)
    )];
    if cli.scripts {
        lines.push(format!(
            "Scripts in the {product} skill call `{program}` by name; prefix only the commands that run them with PATH={}, and never export PATH or run `{program}` by name yourself.",
            json_string(&format!("{}:$PATH", posix_dirname(executable)))
        ));
    }
    lines.join("\n")
}

/// Text of one required runtime-context contribution.
#[derive(Clone)]
pub enum PromptContextText {
    Static(String),
    ReadyGated {
        text: String,
        ready: Arc<dyn Fn() -> bool + Send + Sync>,
    },
}

impl PromptContextText {
    pub fn render(&self) -> String {
        match self {
            Self::Static(text) => text.clone(),
            Self::ReadyGated { text, ready } => {
                if ready() {
                    text.clone()
                } else {
                    String::new()
                }
            }
        }
    }
}

/// Narrow system-prompt registration seam needed by this package. The system-prompt
/// lane owns the concrete registry; integrations only need to adapt these two calls.
pub trait CliPathContextRegistry {
    fn context_order(&self, key: &str) -> i64;
    fn register_context(
        &self,
        registration: PromptContextRegistration,
    ) -> Result<PromptContextDisposer, String>;
}

pub struct PromptContextRegistration {
    pub name: String,
    pub order: i64,
    pub required: bool,
    pub interpolate: bool,
    pub text: PromptContextText,
}

pub type PromptContextDisposer = Box<dyn FnOnce() + Send + 'static>;

/// Register required runtime context that tells the model to run the CLI by its
/// absolute path, not by name. This function keeps the exact registration flags of
/// the oracle (`required: true`, `interpolate: false`, order key `PLUGIN_CLIS`).
pub fn register_cli_path_context(
    registry: &dyn CliPathContextRegistry,
    name: &str,
    cli: CliPathContext,
) -> Result<PromptContextDisposer, String> {
    register_cli_path_context_for_platform(registry, name, cli, NodePlatform::host())
}

/// Platform-explicit form used by tests and non-native host adapters.
pub fn register_cli_path_context_for_platform(
    registry: &dyn CliPathContextRegistry,
    name: &str,
    cli: CliPathContext,
    platform: NodePlatform,
) -> Result<PromptContextDisposer, String> {
    let text = cli_path_context_text(&cli, platform);
    let text = match cli.ready {
        None => PromptContextText::Static(text),
        Some(ready) => PromptContextText::ReadyGated { text, ready },
    };
    registry.register_context(PromptContextRegistration {
        name: name.to_string(),
        order: registry.context_order("PLUGIN_CLIS"),
        required: true,
        interpolate: false,
        text,
    })
}

/// Helper for filesystem-backed adapters: whether an executable path currently exists.
pub fn executable_path_ready(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli() -> CliPathContext {
        CliPathContext::new("Fixture", "fixture-cli", "/opt/fixture/bin/fixture-cli")
    }

    const RUN: &str = "Fixture CLI: run `fixture-cli` by its absolute path \"/opt/fixture/bin/fixture-cli\"; the bare name may resolve to another installation or to none.";

    #[test]
    fn posix_text_matches_the_oracle() {
        assert_eq!(cli_path_context_text(&cli(), NodePlatform::Darwin), RUN);
    }

    #[test]
    fn posix_scripts_text_matches_the_oracle() {
        let mut cli = cli();
        cli.scripts = true;
        assert_eq!(
            cli_path_context_text(&cli, NodePlatform::Linux),
            format!(
                "{RUN}\nScripts in the Fixture skill call `fixture-cli` by name; prefix only the commands that run them with PATH=\"/opt/fixture/bin:$PATH\", and never export PATH or run `fixture-cli` by name yourself."
            )
        );
    }

    #[test]
    fn windows_text_quotes_literals_and_matches_the_oracle() {
        let mut cli = cli();
        cli.executable = "C:\\Users\\O'Brien\\.dsh\\fixture\\fixture-cli.exe".into();
        let run = "Fixture CLI: run `fixture-cli` by its absolute path with the call operator, & 'C:\\Users\\O''Brien\\.dsh\\fixture\\fixture-cli.exe'; the bare name may resolve to another installation or to none.";
        assert_eq!(cli_path_context_text(&cli, NodePlatform::Win32), run);
        cli.scripts = true;
        assert_eq!(
            cli_path_context_text(&cli, NodePlatform::Win32),
            format!(
                "{run}\nScripts in the Fixture skill call `fixture-cli` by name; start only the commands that run them with $env:PATH = 'C:\\Users\\O''Brien\\.dsh\\fixture;' + $env:PATH, and never run `fixture-cli` by name yourself."
            )
        );
    }

    #[test]
    fn dirname_helpers_match_node_common_cases() {
        assert_eq!(posix_dirname("/a/b/c"), "/a/b");
        assert_eq!(posix_dirname("/a"), "/");
        assert_eq!(posix_dirname("a"), ".");
        assert_eq!(win32_dirname("C:\\a\\b\\c.exe"), "C:\\a\\b");
        assert_eq!(win32_dirname("C:\\a"), "C:\\");
    }

    struct Registry {
        registration: std::sync::Mutex<Option<PromptContextText>>,
    }

    impl CliPathContextRegistry for Registry {
        fn context_order(&self, key: &str) -> i64 {
            assert_eq!(key, "PLUGIN_CLIS");
            7
        }

        fn register_context(
            &self,
            registration: PromptContextRegistration,
        ) -> Result<PromptContextDisposer, String> {
            assert_eq!(registration.name, "fixture:cli");
            assert_eq!(registration.order, 7);
            assert!(registration.required);
            assert!(!registration.interpolate);
            *self.registration.lock().unwrap() = Some(registration.text);
            Ok(Box::new(|| {}))
        }
    }

    #[test]
    fn registration_keeps_literal_paths_and_gates_text_on_readiness() {
        let registry = Registry {
            registration: std::sync::Mutex::new(None),
        };
        let ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready_callback = Arc::clone(&ready);
        let mut cli = cli();
        cli.executable = "/opt/{{tools}}/fixture-cli".into();
        cli.ready = Some(Arc::new(move || {
            ready_callback.load(std::sync::atomic::Ordering::SeqCst)
        }));
        let _dispose = register_cli_path_context_for_platform(
            &registry,
            "fixture:cli",
            cli,
            NodePlatform::Linux,
        )
        .unwrap();
        let text = registry.registration.lock().unwrap().clone().unwrap();
        assert_eq!(text.render(), "");
        ready.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(text.render().contains("/opt/{{tools}}/fixture-cli"));
    }
}
