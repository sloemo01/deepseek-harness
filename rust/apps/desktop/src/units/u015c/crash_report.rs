//! Crash report files: complete bounded diagnostics of one fatal Desktop failure.
//!
//! Ported from `apps/desktop/src/crash-report.ts`. File naming, section ordering, retention,
//! permissions, and best-effort failure behavior match the TypeScript implementation.

use std::{
    collections::VecDeque,
    io,
    path::{Path, PathBuf},
};

use dsh_prelude::{
    chrono::{DateTime, SecondsFormat, Utc},
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum CrashReportSource {
    Host,
    WebBoot,
    Renderer,
    Main,
}

impl CrashReportSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::WebBoot => "web-boot",
            Self::Renderer => "renderer",
            Self::Main => "main",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum CrashReportPhase {
    Startup,
    Running,
}

impl CrashReportPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::Running => "running",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CrashReportApp {
    pub name: String,
    pub version: String,
    pub platform: String,
    pub arch: String,
    pub electron: String,
    pub node: String,
    pub locale: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CrashReportInput {
    pub operation_history_planned: Option<bool>,
    pub source: CrashReportSource,
    pub phase: CrashReportPhase,
    /// JSON projection of the failure. Rust has no JavaScript `Error` object; conversion from
    /// native/process errors happens at the integration boundary and this module preserves the
    /// resulting diagnostic deterministically.
    pub error: Value,
    pub host_diagnostic: Option<String>,
    pub renderer_console: Vec<String>,
    pub app: CrashReportApp,
    pub time: DateTime<Utc>,
}

pub const CRASH_REPORT_PREFIX: &str = "crash-";
pub const CRASH_REPORTS_RETAINED: usize = 10;
pub const RENDERER_CONSOLE_MAX_BYTES: usize = 64 * 1024;
pub const ERROR_SECTION_MAX_CHARS: usize = 256 * 1024;

/// Bounded tail of renderer error-level console lines.
#[derive(Clone, Debug)]
pub struct RendererConsoleTail {
    lines: VecDeque<String>,
    bytes: usize,
    max_bytes: usize,
}

impl Default for RendererConsoleTail {
    fn default() -> Self {
        Self::new(RENDERER_CONSOLE_MAX_BYTES)
    }
}

impl RendererConsoleTail {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            max_bytes,
        }
    }

    pub fn push(&mut self, line: impl Into<String>) {
        let line = line.into();
        self.bytes += line.len();
        self.lines.push_back(line);
        while self.lines.len() > 1 && self.bytes > self.max_bytes {
            if let Some(removed) = self.lines.pop_front() {
                self.bytes -= removed.len();
            }
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }
}

fn iso_milliseconds(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn crash_report_file_name(time: DateTime<Utc>, source: CrashReportSource) -> String {
    let iso = iso_milliseconds(time).replace([':', '.'], "-");
    format!("{CRASH_REPORT_PREFIX}{iso}-{}.log", source.as_str())
}

fn valid_report_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("crash-") else {
        return false;
    };
    let Some(rest) = rest.strip_suffix(".log") else {
        return false;
    };
    let Some((_stamp, source)) = rest.rsplit_once('-') else {
        return false;
    };
    // Sources containing '-' are ambiguous with rsplit; validate the complete suffixes exactly.
    let valid_source = rest.ends_with("-host")
        || rest.ends_with("-web-boot")
        || rest.ends_with("-renderer")
        || rest.ends_with("-main");
    if !valid_source {
        return false;
    }
    let _ = source;
    let stamp_len = "2026-09-22T10-30-00-123Z".len();
    let stamp = &rest[..rest.len()
        - if rest.ends_with("-web-boot") {
            "-web-boot".len()
        } else if rest.ends_with("-renderer") {
            "-renderer".len()
        } else {
            "-host".len().max("-main".len())
        }];
    stamp.len() == stamp_len
        && stamp
            .as_bytes()
            .iter()
            .enumerate()
            .all(|(index, byte)| match index {
                4 | 7 | 13 | 16 | 19 => *byte == b'-',
                10 => *byte == b'T',
                23 => *byte == b'Z',
                _ => byte.is_ascii_digit(),
            })
}

fn inspect_string(value: &str) -> String {
    let mut out = String::from("'");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn inspect_json(value: &Value, depth: usize) -> String {
    const MAX_STRING_LENGTH: usize = 64 * 1024;
    const MAX_ARRAY_LENGTH: usize = 100;
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => {
            if value.chars().count() <= MAX_STRING_LENGTH {
                inspect_string(value)
            } else {
                let truncated: String = value.chars().take(MAX_STRING_LENGTH).collect();
                format!("{}... '", inspect_string(&truncated).trim_end_matches('\''))
            }
        }
        Value::Array(values) => {
            if depth == 0 {
                return "[ Array ]".to_string();
            }
            let shown: Vec<_> = values
                .iter()
                .take(MAX_ARRAY_LENGTH)
                .map(|item| inspect_json(item, depth - 1))
                .collect();
            let suffix = if values.len() > MAX_ARRAY_LENGTH {
                format!(", ... {} more items", values.len() - MAX_ARRAY_LENGTH)
            } else {
                String::new()
            };
            format!("[ {}{} ]", shown.join(", "), suffix)
        }
        Value::Object(values) => {
            if depth == 0 {
                return "[Object]".to_string();
            }
            if values.is_empty() {
                return "{}".to_string();
            }
            let body = values
                .iter()
                .map(|(key, value)| format!("{key}: {}", inspect_json(value, depth - 1)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{ {body} }}")
        }
    }
}

fn bounded_error_section(error: &Value) -> String {
    let rendered = match error {
        // Diagnostic errors are commonly transported as plain strings. Node's inspect prints
        // strings quoted, while Error instances print their message; the integration boundary
        // should therefore pass complete inspect text in an object when fidelity is required.
        value => inspect_json(value, 6),
    };
    if rendered.chars().count() <= ERROR_SECTION_MAX_CHARS {
        rendered
    } else {
        let cut: String = rendered.chars().take(ERROR_SECTION_MAX_CHARS).collect();
        format!("{cut}\n… (error section cut at {ERROR_SECTION_MAX_CHARS} characters)")
    }
}

pub fn render_crash_report(input: &CrashReportInput) -> String {
    let header = [
        format!("time: {}", iso_milliseconds(input.time)),
        format!("source: {}", input.source.as_str()),
        format!("phase: {}", input.phase.as_str()),
        format!("app: {} {}", input.app.name, input.app.version),
        format!("platform: {} {}", input.app.platform, input.app.arch),
        format!("electron: {}", input.app.electron),
        format!("node: {}", input.app.node),
        format!("locale: {}", input.app.locale),
        format!("shell pid: {}", std::process::id()),
    ];
    let console_section = if input.renderer_console.is_empty() {
        "(no error-level renderer console output was captured)".to_string()
    } else {
        input.renderer_console.join("\n")
    };
    let mut sections = vec![
        header.join("\n"),
        String::new(),
        "--- error ---".to_string(),
        bounded_error_section(&input.error),
        String::new(),
    ];
    if let Some(diagnostic) = &input.host_diagnostic {
        sections.push("--- host diagnostic (as reported by the Host process) ---".to_string());
        sections.push(diagnostic.clone());
        sections.push(String::new());
    }
    sections.push("--- renderer console (error level, oldest first) ---".to_string());
    sections.push(console_section);
    if input.operation_history_planned == Some(true) {
        sections.push(String::new());
        sections.push("--- auxiliary diagnostics ---".to_string());
        sections.push("Operation history is best effort. Without its completion marker below, it is unavailable or incomplete.".to_string());
        sections.push("Recent operations are context only. Missing records do not establish that no changes occurred.".to_string());
    }
    sections.push(String::new());
    sections.join("\n")
}

fn report_path(directory: &Path, input: &CrashReportInput) -> PathBuf {
    directory.join(crash_report_file_name(input.time, input.source))
}

/// Write one owner-only report. Failure is logged and yields `None`, matching the oracle.
pub async fn write_crash_report(
    directory: impl AsRef<Path>,
    input: &CrashReportInput,
) -> Option<PathBuf> {
    let directory = directory.as_ref();
    let path = report_path(directory, input);
    async fn write(directory: &Path, path: &Path, body: String) -> io::Result<()> {
        dsh_prelude::tokio::fs::create_dir_all(directory).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            dsh_prelude::tokio::fs::set_permissions(
                directory,
                std::fs::Permissions::from_mode(0o700),
            )
            .await?;
        }
        let mut options = dsh_prelude::tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
        }
        let mut file = options.open(path).await?;
        dsh_prelude::tokio::io::AsyncWriteExt::write_all(&mut file, body.as_bytes()).await
    }
    match write(directory, &path, render_crash_report(input)).await {
        Ok(()) => Some(path),
        Err(error) => {
            eprintln!(
                "dsh desktop: crash report could not be written {} {error}",
                path.display()
            );
            None
        }
    }
}

/// Delete the oldest reports beyond `retained`, judged by file-name order, and leave every
/// other file in the directory alone.
pub async fn prune_crash_reports(directory: impl AsRef<Path>, retained: usize) {
    let directory = directory.as_ref();
    let names = match dsh_prelude::tokio::fs::read_dir(directory).await {
        Ok(mut entries) => {
            let mut names = Vec::new();
            loop {
                match entries.next_entry().await {
                    Ok(Some(entry)) => names.push(entry.file_name().to_string_lossy().into_owned()),
                    Ok(None) => break,
                    Err(error) => {
                        eprintln!(
                            "dsh desktop: crash report directory could not be listed {} {error}",
                            directory.display()
                        );
                        return;
                    }
                }
            }
            names
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            eprintln!(
                "dsh desktop: crash report directory could not be listed {} {error}",
                directory.display()
            );
            return;
        }
    };
    let mut reports: Vec<_> = names
        .into_iter()
        .filter(|name| valid_report_name(name))
        .collect();
    reports.sort();
    let excess = reports.len().saturating_sub(retained);
    for name in reports.into_iter().take(excess) {
        let path = directory.join(name);
        if let Err(error) = dsh_prelude::tokio::fs::remove_file(&path).await {
            eprintln!(
                "dsh desktop: stale crash report could not be removed {} {error}",
                path.display()
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn crash_input(
    source: CrashReportSource,
    phase: CrashReportPhase,
    error: Value,
    renderer_console: Vec<String>,
    app: CrashReportApp,
    time: DateTime<Utc>,
) -> CrashReportInput {
    CrashReportInput {
        operation_history_planned: None,
        source,
        phase,
        error,
        host_diagnostic: None,
        renderer_console,
        app,
        time,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::chrono::TimeZone;

    fn input() -> CrashReportInput {
        crash_input(
            CrashReportSource::Host,
            CrashReportPhase::Running,
            dsh_prelude::serde_json::json!({"message":"wrapper","cause":{"message":"ENOENT","syscall":"open"}}),
            vec![],
            CrashReportApp {
                name: "DeepSeek Harness".into(),
                version: "0.1.7".into(),
                platform: "win32".into(),
                arch: "x64".into(),
                electron: "44.0.0".into(),
                node: "24.18.1".into(),
                locale: "zh_CN".into(),
            },
            Utc.with_ymd_and_hms(2026, 9, 22, 10, 30, 0).unwrap()
                + dsh_prelude::chrono::Duration::milliseconds(123),
        )
    }

    #[test]
    fn names_files_by_sortable_time_and_source() {
        assert_eq!(
            crash_report_file_name(input().time, CrashReportSource::WebBoot),
            "crash-2026-09-22T10-30-00-123Z-web-boot.log"
        );
    }

    #[test]
    fn renders_sections_and_terminal_newline() {
        let mut value = input();
        value.host_diagnostic = Some("Error: profile has no cordis.yml".into());
        value.operation_history_planned = Some(true);
        let text = render_crash_report(&value);
        assert!(text.contains("time: 2026-09-22T10:30:00.123Z\nsource: host\nphase: running"));
        assert!(text.contains("--- error ---\n{ message: 'wrapper'"));
        assert!(
            text.contains(
                "--- host diagnostic (as reported by the Host process) ---\nError: profile"
            )
        );
        assert!(text.contains("--- auxiliary diagnostics ---"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn console_tail_drops_complete_oldest_lines() {
        let mut tail = RendererConsoleTail::new(20);
        tail.push("a".repeat(8));
        tail.push("b".repeat(8));
        tail.push("c".repeat(8));
        assert_eq!(tail.snapshot(), vec!["b".repeat(8), "c".repeat(8)]);
        tail.push("d".repeat(40));
        assert_eq!(tail.snapshot(), vec!["d".repeat(40)]);
    }

    #[test]
    fn validates_only_exact_report_names() {
        assert!(valid_report_name("crash-2026-09-01T00-00-00-000Z-main.log"));
        assert!(valid_report_name(
            "crash-2026-09-01T00-00-00-000Z-web-boot.log"
        ));
        assert!(!valid_report_name("crash-notes.log"));
        assert!(!valid_report_name(
            "crash-2026-09-01T00-00-00-000Z-unknown.log"
        ));
    }
}
