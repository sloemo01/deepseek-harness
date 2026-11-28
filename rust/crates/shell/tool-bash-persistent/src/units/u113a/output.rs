pub(super) const RESET: &str = "The persistent bash shell was reset; the next bash call starts from the workspace with a fresh current directory and environment.";
const CLIPPED: &str = "<response clipped><NOTE>To save on context only part of this file has been shown to you. You should retry this tool after you have searched inside the file with `grep -n` in order to find the line numbers of what you are looking for.</NOTE>";
const LOST: &str = "<response clipped><NOTE>The beginning of this command output was dropped by the terminal scrollback limit. The following text is the earliest retained output.</NOTE>\n";

pub(super) struct Markers {
    pub start: String,
    end: String,
}

impl Markers {
    pub fn new() -> Self {
        let nonce = uuid::Uuid::new_v4();
        Self {
            start: format!("__DSH_PERSISTENT_BASH_START_{nonce}__"),
            end: format!("__DSH_PERSISTENT_BASH_END_{nonce}:"),
        }
    }

    pub fn reserve(&self) -> usize {
        self.start.len() + self.end.len() + 32
    }

    pub fn wrap(&self, command: &str) -> String {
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

    pub fn capture(&self, retained: &str, truncated: bool, fallback: &Output) -> Output {
        let end = retained.rfind(&self.end).and_then(|offset| {
            let suffix = &retained[offset + self.end.len()..];
            let (line, _) = suffix.split_once('\n')?;
            let status = line.trim_end_matches('\r').parse::<u32>().ok()?;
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
                text: text.trim_end_matches(['\r', '\n']).to_owned(),
                exit_code,
                incomplete: false,
            };
        }
        if exit_code.is_some() {
            return Output {
                text: text.trim_end_matches(['\r', '\n']).to_owned(),
                exit_code,
                incomplete: true,
            };
        }
        if retained.is_empty() || !truncated {
            let mut output = fallback.clone();
            if !fallback.text.is_empty() && fallback.text.contains(&self.start) {
                output = self.capture(&fallback.text, fallback.incomplete, &Output::default());
            }
            return output;
        }
        Output {
            text: retained.trim_end_matches(['\r', '\n']).to_owned(),
            exit_code: None,
            incomplete: true,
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
