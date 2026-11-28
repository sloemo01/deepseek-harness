//! Cross-platform native path and text-document openers for Host UI integrations.

use std::path::Path;
use std::sync::Arc;

use super::host_environment::{
    HostEnvironmentFacts, current_platform, current_process_env, is_wsl,
};
use super::runner::{
    NativeCommandError, NativeCommandErrorCode, NativeCommandRunner, NativeCommandSignal,
    TokioNativeCommandRunner, WindowVisibility,
};
use super::types::ProcessEnv;

static PRODUCTION_RUNNER: TokioNativeCommandRunner = TokioNativeCommandRunner;

/// Injectable platform facts for deterministic adapter tests.
#[derive(Clone, Default)]
pub struct PathOpenerInternals {
    pub platform: Option<String>,
    /// Kernel release override used to distinguish WSL from desktop Linux.
    pub os_release: Option<String>,
    /// Environment used for WSL markers and the desktop Linux browser convention.
    pub env: Option<ProcessEnv>,
    pub run: Option<Arc<dyn NativeCommandRunner>>,
}

impl PathOpenerInternals {
    pub fn facts(&self) -> HostEnvironmentFacts {
        HostEnvironmentFacts {
            platform: self.platform.clone(),
            env: self.env.clone(),
            os_release: self.os_release.clone(),
        }
    }
}

pub(crate) fn platform_of(internals: &PathOpenerInternals) -> String {
    internals.platform.clone().unwrap_or_else(current_platform)
}

pub(crate) fn runner<'a>(internals: &'a PathOpenerInternals) -> &'a dyn NativeCommandRunner {
    internals.run.as_deref().unwrap_or(&PRODUCTION_RUNNER)
}

pub(crate) fn environment(internals: &PathOpenerInternals) -> ProcessEnv {
    internals.env.clone().unwrap_or_else(current_process_env)
}

/// Documents a browser renders, as opposed to ones an editor merely edits.
fn browser_document(path: &str) -> bool {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| format!(".{}", extension.to_lowercase()));
    extension
        .is_some_and(|extension| matches!(extension.as_str(), ".html" | ".htm" | ".xhtml" | ".svg"))
}

fn skip_regex_whitespace(text: &str, mut position: usize) -> usize {
    while text[position..]
        .chars()
        .next()
        .is_some_and(char::is_whitespace)
    {
        position += text[position..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(0);
    }
    position
}

fn match_version_assignment(text: &str, start: usize) -> Option<usize> {
    let name = "LSHandlerPreferredVersions";
    if !text[start..].starts_with(name) {
        return None;
    }
    let mut position = skip_regex_whitespace(text, start + name.len());
    if text[position..].strip_prefix('=').is_none() {
        return None;
    }
    position = skip_regex_whitespace(text, position + 1);
    if text[position..].strip_prefix('{').is_none() {
        return None;
    }
    position += 1;
    let close = text[position..].find('}')? + position;
    position = close + 1;
    if text[position..].strip_prefix(';').is_none() {
        return None;
    }
    Some(position + 1)
}

fn strip_macos_version_assignments(plist: &str) -> String {
    let mut output = String::with_capacity(plist.len());
    let mut position = 0;
    while position < plist.len() {
        if plist[position..].starts_with("LSHandlerPreferredVersions")
            && let Some(end) = match_version_assignment(plist, position)
        {
            position = end;
            continue;
        }
        let character = plist[position..].chars().next().unwrap();
        output.push(character);
        position += character.len_utf8();
    }
    output
}

fn match_https_assignment(block: &str, start: usize) -> bool {
    let name = "LSHandlerURLScheme";
    if !block[start..].starts_with(name) {
        return false;
    }
    let mut position = skip_regex_whitespace(block, start + name.len());
    if !block[position..].starts_with('=') {
        return false;
    }
    position = skip_regex_whitespace(block, position + 1);
    if block[position..].starts_with('"') {
        position += 1;
    }
    let Some(after_value) = block[position..].strip_prefix("https") else {
        return false;
    };
    let mut end = position + "https".len();
    let _ = after_value;
    if block[end..].starts_with('"') {
        end += 1;
    }
    block[end..].starts_with(';')
}

fn scheme_https_assignment(block: &str) -> bool {
    let mut position = 0;
    while let Some(offset) = block[position..].find("LSHandlerURLScheme") {
        let start = position + offset;
        if match_https_assignment(block, start) {
            return true;
        }
        position = start + 1;
    }
    false
}

fn match_role_assignment(block: &str, start: usize) -> Option<String> {
    let name = "LSHandlerRoleAll";
    if !block[start..].starts_with(name) {
        return None;
    }
    let mut position = skip_regex_whitespace(block, start + name.len());
    if !block[position..].starts_with('=') {
        return None;
    }
    position = skip_regex_whitespace(block, position + 1);
    if block[position..].starts_with('"') {
        position += 1;
    }
    let value_start = position;
    while block[position..].chars().next().is_some_and(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
    }) {
        position += block[position..]
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or(0);
    }
    if position == value_start {
        return None;
    }
    let value = &block[value_start..position];
    if block[position..].starts_with('"') {
        position += 1;
    }
    block[position..]
        .starts_with(';')
        .then(|| value.to_string())
}

fn role_all_assignment(block: &str) -> Option<String> {
    let mut position = 0;
    while let Some(offset) = block[position..].find("LSHandlerRoleAll") {
        let start = position + offset;
        if let Some(value) = match_role_assignment(block, start) {
            return Some(value);
        }
        position = start + 1;
    }
    None
}

/// The macOS bundle registered for `https`, as LaunchServices records it.
fn mac_bundle_for_https(plist: &str) -> Option<String> {
    let stripped = strip_macos_version_assignments(plist);
    for (open, _) in stripped.match_indices('{') {
        let mut position = open + 1;
        let mut close = None;
        while position < stripped.len() {
            let character = stripped[position..].chars().next()?;
            if character == '{' {
                break;
            }
            if character == '}' {
                close = Some(position);
                break;
            }
            position += character.len_utf8();
        }
        let Some(close) = close else {
            continue;
        };
        let block = &stripped[open + 1..close];
        if scheme_https_assignment(block) {
            return role_all_assignment(block);
        }
    }
    None
}

/// Open one browser-renderable document with the default browser when the
/// platform can name one.
async fn open_in_browser(
    path: &str,
    signal: &NativeCommandSignal,
    platform: &str,
    run: &dyn NativeCommandRunner,
    env: &ProcessEnv,
) -> Result<bool, NativeCommandError> {
    if platform == "darwin" {
        let result = run
            .run(
                "defaults",
                &[
                    "read".to_string(),
                    "com.apple.LaunchServices/com.apple.launchservices.secure".to_string(),
                ],
                signal,
                WindowVisibility::Hidden,
            )
            .await;
        let stdout = match result {
            Ok(output) => output.stdout,
            Err(_) => return Ok(false),
        };
        let Some(bundle) = mac_bundle_for_https(&stdout) else {
            return Ok(false);
        };
        run.run(
            "open",
            &["-b".to_string(), bundle, path.to_string()],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
        return Ok(true);
    }
    if platform == "linux" {
        let browser = env.get("BROWSER").filter(|browser| !browser.is_empty());
        let Some(browser) = browser else {
            return Ok(false);
        };
        run.run(
            browser,
            &[path.to_string()],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
        return Ok(true);
    }
    Ok(false)
}

/// Native path-open intent; macOS distinguishes text editing from file association.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathOpenIntent {
    Default,
    Association,
    TextEditor,
}

fn present(value: Option<&String>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

fn percent_encode_windows_url_path(path: &str) -> String {
    let mut output = String::with_capacity(path.len());
    for character in path.chars() {
        if character == '/' || character == ':' {
            output.push(character);
        } else if character.is_ascii() {
            let byte = character as u8;
            let bare = character.is_ascii_alphanumeric()
                || matches!(
                    character,
                    '!' | '$'
                        | '&'
                        | '\''
                        | '('
                        | ')'
                        | '*'
                        | '+'
                        | ','
                        | '-'
                        | '.'
                        | ';'
                        | '='
                        | '@'
                        | '_'
                );
            if bare {
                output.push(character);
            } else {
                output.push_str(&format!("%{byte:02X}"));
            }
        } else {
            // Explorer rejects percent-encoded non-ASCII in a file URI but resolves
            // the literal characters. Node first percent-encodes and the TypeScript
            // adapter decodes contiguous non-ASCII bytes back to this same spelling.
            output.push(character);
        }
    }
    output
}

fn punycode_digit(value: u32) -> char {
    match value {
        0..=25 => (b'a' + value as u8) as char,
        26..=35 => (b'0' + (value as u8 - 26)) as char,
        _ => unreachable!(),
    }
}

fn punycode_adapt(mut delta: u32, points: u32, first: bool) -> u32 {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points;
    let mut shifts = 0;
    while delta > ((BASE - TMIN) * TMAX) / 2 {
        delta /= BASE - TMIN;
        shifts += BASE;
    }
    shifts + (((BASE - TMIN + 1) * delta) / (delta + SKEW))
}

fn punycode_encode(label: &str) -> String {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const INITIAL_N: u32 = 128;
    const INITIAL_BIAS: u32 = 72;
    let codepoints: Vec<u32> = label.chars().map(|character| character as u32).collect();
    let mut output = String::new();
    for character in label.chars() {
        if character.is_ascii() {
            output.push(character);
        }
    }
    let basic = output.chars().count() as u32;
    let mut handled = basic;
    if basic > 0 && handled < codepoints.len() as u32 {
        output.push('-');
    }
    let mut n = INITIAL_N;
    let mut delta = 0u32;
    let mut bias = INITIAL_BIAS;
    while handled < codepoints.len() as u32 {
        let Some(minimum) = codepoints.iter().copied().filter(|point| *point >= n).min() else {
            break;
        };
        delta = delta.saturating_add((minimum - n).saturating_mul(handled + 1));
        n = minimum;
        for point in &codepoints {
            if *point < n {
                delta = delta.saturating_add(1);
            }
            if *point == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let threshold = if k <= bias {
                        TMIN
                    } else if k >= bias + TMAX {
                        TMAX
                    } else {
                        k - bias
                    };
                    if q < threshold {
                        break;
                    }
                    let base_minus_threshold = BASE - threshold;
                    output.push(punycode_digit(
                        threshold + ((q - threshold) % base_minus_threshold),
                    ));
                    q = (q - threshold) / base_minus_threshold;
                    k += BASE;
                }
                output.push(punycode_digit(q));
                bias = punycode_adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.saturating_add(1);
        n = n.saturating_add(1);
    }
    output
}

/// Encode one UNC host with the lowercase/IDNA spelling a URL host receives.
/// ASCII-only names keep the URL grammar's literal punctuation (notably the
/// `wsl$` host Windows uses for WSL shares); non-ASCII labels use punycode.
fn encode_url_host(host: &str) -> String {
    if host.starts_with('[') && host.ends_with(']') {
        return host.to_ascii_lowercase();
    }
    host.to_lowercase()
        .split('.')
        .map(|label| {
            if label.is_ascii() {
                label.to_string()
            } else {
                format!("xn--{}", punycode_encode(label))
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn strip_verbatim_prefix(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with("\\\\?\\unc\\") {
        format!("\\\\{}", &path[8..])
    } else if lower.starts_with("\\\\?\\") {
        path[4..].to_string()
    } else {
        path.to_string()
    }
}

fn normalize_windows_absolute(path: &str) -> String {
    let path = strip_verbatim_prefix(path).replace('\\', "/");
    let trailing = path.ends_with('/');
    let unc = path.starts_with("//");
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let root_parts = if unc { 2 } else { 1 };
    let mut normalized: Vec<&str> = Vec::new();
    for (index, part) in parts.into_iter().enumerate() {
        if unc && index < root_parts {
            normalized.push(part);
            continue;
        }
        if part == "." {
            continue;
        }
        if part == ".." {
            if normalized.len() > root_parts {
                normalized.pop();
            }
            continue;
        }
        normalized.push(part);
    }
    let mut output = if unc {
        format!("//{}", normalized.join("/"))
    } else if let Some(drive) = normalized.first() {
        if normalized.len() == 1 {
            format!("{drive}/")
        } else {
            normalized.join("/")
        }
    } else {
        String::new()
    };
    if trailing && !output.ends_with('/') {
        output.push('/');
    }
    output
}

/// Encode one Windows path as the target Explorer can receive intact.
pub(crate) fn explorer_target(windows_path: &str) -> String {
    let normalized = normalize_windows_absolute(windows_path);
    let href = if let Some(unc) = normalized.strip_prefix("//") {
        let (host, rest) = unc.split_once('/').unwrap_or((unc, ""));
        let encoded_host = encode_url_host(host);
        let encoded_rest = percent_encode_windows_url_path(rest);
        format!("file://{encoded_host}/{encoded_rest}")
    } else {
        let mut encoded_path = percent_encode_windows_url_path(&normalized);
        if !cfg!(windows)
            && encoded_path.len() == 3
            && encoded_path.as_bytes()[1] == b':'
            && encoded_path.ends_with('/')
        {
            // Node restores a drive-root trailing separator against POSIX `/` when
            // running off Windows, producing the observable double slash.
            encoded_path.push('/');
        }
        format!("file:///{encoded_path}")
    };
    href.replace(',', "%2C").replace('=', "%3D")
}

/// Hand one target to Explorer, accepting its delegated-handoff exit code.
async fn run_explorer(
    args: &[String],
    signal: &NativeCommandSignal,
    run: &dyn NativeCommandRunner,
) -> Result<(), NativeCommandError> {
    match run
        .run("explorer.exe", args, signal, WindowVisibility::Visible)
        .await
    {
        Ok(_) => Ok(()),
        Err(error) => {
            signal.throw_if_aborted()?;
            if error.code == Some(NativeCommandErrorCode::Exit(1)) {
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

async fn open_windows_path(
    path: &str,
    signal: &NativeCommandSignal,
    run: &dyn NativeCommandRunner,
) -> Result<(), NativeCommandError> {
    run_explorer(&[explorer_target(path)], signal, run).await
}

pub(crate) fn trim_trailing_crlf(text: &str) -> &str {
    text.trim_end_matches(['\r', '\n'])
}

/// Translate a WSL path before handing it to the Windows desktop.
async fn open_wsl_path(
    path: &str,
    signal: &NativeCommandSignal,
    run: &dyn NativeCommandRunner,
) -> Result<(), NativeCommandError> {
    let translated = run
        .run(
            "wslpath",
            &["-w".to_string(), path.to_string()],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
    signal.throw_if_aborted()?;
    let windows_path = trim_trailing_crlf(&translated.stdout);
    if windows_path.is_empty() {
        return Err(NativeCommandError::invalid(
            "wslpath returned no Windows path",
        ));
    }
    open_windows_path(windows_path, signal, run).await
}

/// Dispatch one shell-free platform command for the requested open intent.
async fn open_native_path_with_intent(
    path: &str,
    signal: &NativeCommandSignal,
    intent: PathOpenIntent,
    internals: &PathOpenerInternals,
) -> Result<(), NativeCommandError> {
    let platform = platform_of(internals);
    let run = runner(internals);
    let env = environment(internals);
    let wsl = platform == "linux" && is_wsl(&internals.facts());

    if !wsl
        && intent == PathOpenIntent::Default
        && browser_document(path)
        && open_in_browser(path, signal, &platform, run, &env).await?
    {
        return Ok(());
    }

    if platform == "darwin" {
        let args = if intent == PathOpenIntent::TextEditor {
            vec!["-t".to_string(), path.to_string()]
        } else {
            vec![path.to_string()]
        };
        run.run("open", &args, signal, WindowVisibility::Hidden)
            .await?;
        return Ok(());
    }

    if platform == "win32" {
        return open_windows_path(path, signal, run).await;
    }

    if platform == "linux" {
        if wsl {
            return open_wsl_path(path, signal, run).await;
        }
        run.run(
            "xdg-open",
            &[path.to_string()],
            signal,
            WindowVisibility::Hidden,
        )
        .await?;
        return Ok(());
    }

    Err(NativeCommandError::invalid(format!(
        "native path opener is unsupported on {platform}"
    )))
}

/// Whether [`open_native_path`] plausibly reaches a desktop on this host.
pub fn can_open_native_path(internals: &PathOpenerInternals) -> bool {
    let platform = platform_of(internals);
    if platform == "darwin" || platform == "win32" {
        return true;
    }
    if platform != "linux" {
        return false;
    }
    let env = environment(internals);
    is_wsl(&internals.facts()) || present(env.get("DISPLAY")) || present(env.get("WAYLAND_DISPLAY"))
}

/// Open a filesystem path with the operating system's default application, or
/// with the default browser when the path names a document a browser renders.
pub async fn open_native_path(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<(), NativeCommandError> {
    open_native_path_with_intent(path, signal, PathOpenIntent::Default, internals).await
}

/// Open a filesystem path through its file-type association, including HTML and SVG.
pub async fn open_native_associated_path(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<(), NativeCommandError> {
    open_native_path_with_intent(path, signal, PathOpenIntent::Association, internals).await
}

/// Open a text document for editing; macOS bypasses the file-type association.
pub async fn open_native_text_file(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<(), NativeCommandError> {
    open_native_path_with_intent(path, signal, PathOpenIntent::TextEditor, internals).await
}

/// File-manager behavior available on the serving Host, including WSL's Windows desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NativeFileManager {
    Finder,
    Explorer,
    Directory,
}

/// Identify the native file-manager action without inspecting the browser's platform.
pub fn native_file_manager(internals: &PathOpenerInternals) -> Option<NativeFileManager> {
    let platform = platform_of(internals);
    if platform == "darwin" {
        return Some(NativeFileManager::Finder);
    }
    if platform == "win32" || (platform == "linux" && is_wsl(&internals.facts())) {
        return Some(NativeFileManager::Explorer);
    }
    (platform == "linux").then_some(NativeFileManager::Directory)
}

fn parent_directory(path: &str) -> String {
    Path::new(path)
        .parent()
        .map(|parent| parent.display().to_string())
        .filter(|parent| !parent.is_empty())
        .unwrap_or_else(|| if cfg!(windows) { "." } else { "/" }.to_string())
}

/// Reveal a file in Finder or Explorer, or open its parent in the Linux default
/// file manager.
pub async fn reveal_native_path(
    path: &str,
    signal: &NativeCommandSignal,
    internals: &PathOpenerInternals,
) -> Result<(), NativeCommandError> {
    signal.throw_if_aborted()?;
    let platform = platform_of(internals);
    let run = runner(internals);
    let mut scoped = internals.clone();
    scoped.platform = Some(platform.clone());
    let manager = native_file_manager(&scoped);
    match manager {
        Some(NativeFileManager::Finder) => {
            run.run(
                "open",
                &["-R".to_string(), path.to_string()],
                signal,
                WindowVisibility::Hidden,
            )
            .await?;
            Ok(())
        }
        Some(NativeFileManager::Explorer) => {
            let mut windows_path = path.to_string();
            if platform == "linux" {
                let translated = run
                    .run(
                        "wslpath",
                        &["-w".to_string(), path.to_string()],
                        signal,
                        WindowVisibility::Hidden,
                    )
                    .await?;
                signal.throw_if_aborted()?;
                let translated = trim_trailing_crlf(&translated.stdout);
                if translated.is_empty() {
                    return Err(NativeCommandError::invalid(
                        "wslpath returned no Windows path",
                    ));
                }
                windows_path = translated.to_string();
            }
            run_explorer(
                &["/select,".to_string(), explorer_target(&windows_path)],
                signal,
                run,
            )
            .await
        }
        Some(NativeFileManager::Directory) => {
            run.run(
                "xdg-open",
                &[parent_directory(path)],
                signal,
                WindowVisibility::Hidden,
            )
            .await?;
            Ok(())
        }
        None => Err(NativeCommandError::invalid(format!(
            "native file manager is unsupported on {platform}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_explorer_targets() {
        for (path, target) in [
            (
                "C:\\work\\o'reilly, & 100%.txt",
                "file:///C:/work/o'reilly%2C%20&%20100%25.txt",
            ),
            ("C:\\work\\plain.txt", "file:///C:/work/plain.txt"),
            ("C:\\work\\my report.txt", "file:///C:/work/my%20report.txt"),
            ("C:\\work\\key=value.txt", "file:///C:/work/key%3Dvalue.txt"),
            (
                "C:\\my files\\报告,#%.txt",
                "file:///C:/my%20files/报告%2C%23%25.txt",
            ),
            ("C:\\目录\\a,b=c.txt", "file:///C:/目录/a%2Cb%3Dc.txt"),
            (
                "\\\\server\\share\\a,b.txt",
                "file://server/share/a%2Cb.txt",
            ),
            ("\\\\?\\C:\\work\\a,b.txt", "file:///C:/work/a%2Cb.txt"),
            (
                "\\\\?\\UNC\\server\\share\\a,b.txt",
                "file://server/share/a%2Cb.txt",
            ),
            ("\\\\.\\C:\\work\\a,b.txt", "file://./C:/work/a%2Cb.txt"),
            (
                "\\\\wsl$\\Ubuntu\\home\\t,est a.txt",
                "file://wsl$/Ubuntu/home/t%2Cest%20a.txt",
            ),
            (
                "\\\\服务器\\share\\a.txt",
                "file://xn--zfru1ggxt/share/a.txt",
            ),
            ("\\\\SERVER\\share\\a.txt", "file://server/share/a.txt"),
            ("\\\\[::1]\\share\\x.txt", "file://[::1]/share/x.txt"),
        ] {
            assert_eq!(explorer_target(path), target, "{path}");
        }
    }

    #[test]
    fn parses_https_bundle_after_stripping_nested_versions() {
        let plist = r#"{
          LSHandlers = (
            {
              LSHandlerPreferredVersions = { LSHandlerRoleAll = "-"; };
              LSHandlerRoleAll = "com.google.chrome";
              LSHandlerURLScheme = https;
            }
          );
        }"#;
        assert_eq!(
            mac_bundle_for_https(plist).as_deref(),
            Some("com.google.chrome")
        );
    }
}
