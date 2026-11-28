use dsh_fs_fs::units::u113a::tool_facade::{ToolContext, ToolError};
use dsh_fs_fs::{FsError, FsErrorCode, FsTarget};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
pub struct ReadCaps {
    pub limit: usize,
    pub max_line_length: usize,
    pub max_bytes: usize,
    pub max_file_bytes: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResult {
    pub path: String,
    pub offset: usize,
    pub lines: Vec<Line>,
    pub total_lines: usize,
}

#[derive(Deserialize, Serialize)]
pub struct Line {
    pub number: usize,
    pub text: String,
}

pub fn build(
    bytes: &[u8],
    target: &FsTarget,
    offset: usize,
    limit: usize,
    caps: ReadCaps,
    context: &ToolContext,
) -> Result<ReadResult, ToolError> {
    let not_text = |detail| FsError::at(FsErrorCode::NotText, "read", &target.display_path, detail);
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Err(not_text("binary file").into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| not_text("invalid UTF-8 text"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = Vec::new();
    let mut total_lines = 0;
    let mut remaining = caps.max_bytes;
    let mut capped = false;
    for raw in text.split_terminator('\n') {
        context.check_cancelled()?;
        total_lines += 1;
        if total_lines < offset || lines.len() >= limit || capped {
            continue;
        }
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let mut utf16 = raw.encode_utf16();
        let kept = utf16
            .by_ref()
            .take(caps.max_line_length)
            .collect::<Vec<_>>();
        let text = if utf16.next().is_some() {
            format!(
                "{}... (line truncated to {} chars)",
                String::from_utf16_lossy(&kept),
                caps.max_line_length
            )
        } else {
            raw.to_owned()
        };
        let length = text.len().saturating_add(usize::from(!lines.is_empty()));
        if length > remaining {
            capped = true;
            continue;
        }
        remaining -= length;
        lines.push(Line {
            number: total_lines,
            text,
        });
    }
    if offset > total_lines && !(offset == 1 && total_lines == 0) {
        return Err(FsError::new(
            FsErrorCode::NotFound,
            format!(
                "offset {offset} is out of range for \"{}\" ({total_lines} lines)",
                target.display_path.display()
            ),
        )
        .into());
    }
    Ok(ReadResult {
        path: super::display_path(&target.key),
        offset,
        lines,
        total_lines,
    })
}

impl ReadResult {
    pub fn render(&self, limit: usize) -> String {
        use std::fmt::Write;
        let end = self
            .lines
            .last()
            .map_or(self.offset.saturating_sub(1), |line| line.number);
        let mut body = String::new();
        for line in &self.lines {
            writeln!(body, "{}: {}", line.number, line.text).unwrap();
        }
        if !body.is_empty() {
            body.push('\n');
        }
        if end < self.total_lines {
            if self.lines.len() < limit {
                write!(
                    body,
                    "(Output capped. Showing lines {}-{end}. Use offset={} to continue.)",
                    self.offset,
                    end + 1
                )
                .unwrap();
            } else {
                write!(
                    body,
                    "(Showing lines {}-{end} of {}. Use offset={} to continue.)",
                    self.offset,
                    self.total_lines,
                    end + 1
                )
                .unwrap();
            }
        } else {
            write!(body, "(End of file - total {} lines)", self.total_lines).unwrap();
        }
        format!(
            "<path>{}</path>\n<type>file</type>\n<content>\n{body}\n</content>",
            self.path
        )
    }
}
