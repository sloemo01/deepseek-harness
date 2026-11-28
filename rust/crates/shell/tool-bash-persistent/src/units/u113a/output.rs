pub(super) const RESET: &str = "The persistent bash shell was reset; the next bash call starts from the workspace with a fresh current directory and environment.";
const CLIPPED: &str = "<response clipped><NOTE>To save on context only part of this file has been shown to you. You should retry this tool after you have searched inside the file with `grep -n` in order to find the line numbers of what you are looking for.</NOTE>";
const LOST: &str = "<response clipped><NOTE>The beginning of this command output was dropped by the terminal scrollback limit. The following text is the earliest retained output.</NOTE>\n";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Bash,
    PowerShell,
}

impl Dialect {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::PowerShell => "pwsh",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::PowerShell => "PowerShell",
        }
    }
    pub(super) fn reset_message(self) -> &'static str {
        match self {
            Self::Bash => RESET,
            Self::PowerShell => {
                "The persistent pwsh shell was reset; the next pwsh call starts from the workspace with a fresh current directory and environment."
            }
        }
    }
}

pub(super) struct Markers {
    pub start: String,
    end: String,
    dialect: Dialect,
    pub wrapper: String,
}

impl Markers {
    pub fn new(dialect: Dialect, command: &str) -> Self {
        let nonce = uuid::Uuid::new_v4();
        let name = dialect.name().to_ascii_uppercase();
        let mut markers = Self {
            start: format!("__DSH_PERSISTENT_{name}_START_{nonce}__"),
            end: format!("__DSH_PERSISTENT_{name}_END_{nonce}:"),
            dialect,
            wrapper: String::new(),
        };
        markers.wrapper = markers.wrap(command);
        markers
    }

    pub fn reserve(&self) -> usize {
        self.start.len() + self.end.len() + 32
    }

    pub fn wrap(&self, command: &str) -> String {
        if self.dialect == Dialect::PowerShell {
            let body = command
                .replace('`', "``")
                .replace('"', "`\"")
                .replace('$', "`$")
                .replace('\r', "")
                .replace('\n', "`n")
                .replace('\x1b', "`e");
            return format!(
                "Write-Output '{}'; $LASTEXITCODE = $null; $__s = 1; try {{ Invoke-Expression \"{body}\"; $__ok = $? }} catch {{ $__ok = $false }}; if ($null -ne $LASTEXITCODE) {{ $__s = [int]$LASTEXITCODE }} else {{ $__s = if ($__ok) {{ 0 }} else {{ 1 }} }}; Write-Output ('{}' + $__s)",
                self.start, self.end
            );
        }
        let literal = command
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
            .replace('\r', "\\r")
            .replace('\n', "\\n");
        format!(
            "printf '%s\\n' $'{}'; eval -- $'{literal}'; __dsh_persistent_bash_status=$?; printf '%s%s\\n' $'{}' \"$__dsh_persistent_bash_status\"",
            self.start, self.end
        )
    }

    pub fn capture(&self, retained: &str, _truncated: bool, fallback: &Output) -> Output {
        let cleaned;
        let retained = if self.dialect == Dialect::PowerShell && retained.contains(&self.wrapper) {
            cleaned = retained.replace(&self.wrapper, "");
            &cleaned
        } else {
            retained
        };
        let end = retained.rfind(&self.end).and_then(|offset| {
            let suffix = &retained[offset + self.end.len()..];
            let (line, _) = suffix.split_once('\n')?;
            let line = line.trim_end_matches('\r');
            let line = if self.dialect == Dialect::PowerShell {
                line.trim_end_matches(' ')
            } else {
                line
            };
            let status = line.parse::<u32>().ok()?;
            Some((offset, status))
        });
        let (text, exit_code) = end.map_or((retained, None), |(end, status)| {
            (&retained[..end], Some(status))
        });
        if let Some(start) = text.rfind(&self.start) {
            let text = text[start + self.start.len()..]
                .strip_prefix("\r\n")
                .or_else(|| text[start + self.start.len()..].strip_prefix('\n'))
                .unwrap_or(&text[start + self.start.len()..]);
            return Output {
                text: self.trim(text).to_owned(),
                exit_code,
                incomplete: false,
            };
        }
        if exit_code.is_some() {
            return Output {
                text: self.trim(text).to_owned(),
                exit_code,
                incomplete: true,
            };
        }
        let fallback_start = fallback.text.rfind(&self.start);
        let after_start = match fallback_start {
            Some(index) => {
                let slice = &fallback.text[index + self.start.len()..];
                slice
                    .strip_prefix("\r\n")
                    .or_else(|| slice.strip_prefix('\n'))
                    .unwrap_or(slice)
            }
            None => fallback.text.as_str(),
        };
        let before_end = match after_start.rfind(&self.end) {
            Some(index) => &after_start[..index],
            None => after_start,
        };
        Output {
            text: self.trim(before_end).to_owned(),
            exit_code: None,
            incomplete: fallback.incomplete || fallback_start.is_none(),
        }
    }

    fn trim<'a>(&self, text: &'a str) -> &'a str {
        match self.dialect {
            Dialect::Bash => text.trim_end_matches(['\r', '\n']),
            Dialect::PowerShell => text
                .strip_suffix("\r\n")
                .or_else(|| text.strip_suffix('\n'))
                .unwrap_or(text),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Output {
    pub text: String,
    pub exit_code: Option<u32>,
    pub incomplete: bool,
}

impl Output {
    pub fn render(&self, cap: usize) -> String {
        let mut rendered = String::new();
        if self.incomplete && !self.text.is_empty() {
            rendered.push_str(LOST);
        }
        let mut left = cap;
        let end = self
            .text
            .char_indices()
            .find(|(_, c)| {
                if c.len_utf16() > left {
                    true
                } else {
                    left -= c.len_utf16();
                    false
                }
            })
            .map_or(self.text.len(), |(index, _)| index);
        rendered.push_str(&self.text[..end]);
        if self.incomplete || end != self.text.len() {
            rendered.push_str(CLIPPED);
        }
        if let Some(status) = self.exit_code {
            if !rendered.is_empty() {
                rendered.push('\n');
            }
            rendered.push_str(&format!("[Command finished with exit code {status}]"));
        }
        rendered
    }
}

pub(super) fn trim_output(text: &mut String, cap: usize, extra: usize) -> bool {
    let max = cap.saturating_mul(4).saturating_add(extra);
    if text.len() <= max {
        return false;
    }
    let offset = text.ceil_char_boundary(text.len() - max);
    text.drain(..offset);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_escapes_input_and_ignores_echoed_markers() {
        let markers = Markers::new(Dialect::PowerShell, "\"\n\r`$\x1b");
        assert!(markers.wrapper.contains("`\"`n```$`e"));
        assert!(!markers.wrapper.contains(['\r', '\n']));
        let fallback = Output::default();
        assert!(
            markers
                .capture(&markers.wrapper, false, &fallback)
                .exit_code
                .is_none()
        );
        let output = format!(
            "{}\r\n{}\r\nhello\r\n\r\n{}1  \r\n",
            markers.wrapper, markers.start, markers.end
        );
        assert_eq!(
            markers.capture(&output, false, &fallback).render(1024),
            "hello\r\n\n[Command finished with exit code 1]"
        );
    }

    #[test]
    fn partial_output_prefers_fallback_when_scrollback_lacks_start() {
        let markers = Markers::new(Dialect::Bash, "true");
        let retained = format!("earliest retained line\nmore output\n{}x\n", markers.end);
        // The end marker without a parseable status line keeps the command
        // unsettled; the partial render falls back to incremental output.
        let fallback = Output {
            text: format!("{}\nincremental line\n", markers.start),
            exit_code: None,
            incomplete: false,
        };
        let capture = markers.capture(&retained, true, &fallback);
        assert_eq!(capture.text, "incremental line");
        assert!(!capture.incomplete);
        assert_eq!(capture.exit_code, None);
        // Without the start marker anywhere, the raw fallback is used and the
        // truncation of the fallback stream is reflected in `incomplete`.
        let fallback = Output {
            text: "dropped beginning\n".into(),
            exit_code: None,
            incomplete: true,
        };
        let capture = markers.capture(&retained, true, &fallback);
        assert_eq!(capture.text, "dropped beginning");
        assert!(capture.incomplete);
        assert!(capture.render(1024).starts_with(LOST));
    }
}
