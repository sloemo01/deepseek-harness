//! Console renderer/exporter for the vendored Cordis logger.
//!
//! Ported behavior includes the `[E/W/I/D]` prefix, aligned/logger-colored label,
//! multiline indentation, `yyyy-MM-dd hh:mm:ss`-style time templates, and elapsed
//! `+Nms` suffixes. Output emission is injectable so tests and native hosts do
//! not need to capture process stdout.

use dsh_prelude::{
    chrono::{DateTime, Local},
    serde_json::Value,
};
use dsh_vendor_cordis::units::u097a::{Exporter, LoggerFormat, LoggerType, Message};
use std::{
    collections::BTreeMap,
    io::Write,
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelAlign {
    #[default]
    Left,
    Right,
}

/// Formatting options for the logger name label.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LabelStyle {
    pub width: Option<usize>,
    pub margin: Option<usize>,
    pub align: LabelAlign,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleConfig {
    pub colors: u8,
    pub show_time: Option<String>,
    pub show_diff: bool,
    pub max_length: usize,
    pub levels: BTreeMap<String, u8>,
    pub label: Option<LabelStyle>,
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self {
            colors: 0,
            show_time: Some("yyyy-MM-dd hh:mm:ss ".into()),
            show_diff: false,
            max_length: 10240,
            levels: BTreeMap::new(),
            label: None,
        }
    }
}

pub type ConsoleSink = Arc<dyn Fn(&str) + Send + Sync>;

pub fn stdout_sink() -> ConsoleSink {
    Arc::new(|line| {
        let _ = writeln!(std::io::stdout(), "{line}");
    })
}

/// Console exporter. In upstream this is a Cordis plugin; in this vendor unit it
/// is the exporter primitive installed by that plugin/host integration.
pub struct ConsoleExporter {
    pub config: ConsoleConfig,
    sink: ConsoleSink,
    timestamp: Mutex<Option<i64>>,
}

impl ConsoleExporter {
    pub fn new(config: ConsoleConfig, sink: ConsoleSink) -> Self {
        Self {
            config,
            sink,
            timestamp: Mutex::new(None),
        }
    }

    fn template_time(template: &str, ts: i64) -> String {
        let datetime = DateTime::from_timestamp_millis(ts)
            .unwrap_or_else(|| DateTime::from_timestamp_millis(0).unwrap())
            .with_timezone(&Local);
        let mut result = template.to_owned();
        let replacements = [
            ("yyyy", datetime.format("%Y").to_string()),
            ("MM", datetime.format("%m").to_string()),
            ("dd", datetime.format("%d").to_string()),
            ("hh", datetime.format("%H").to_string()),
            ("mm", datetime.format("%M").to_string()),
            ("ss", datetime.format("%S").to_string()),
            ("SSS", datetime.format("%3f").to_string()),
        ];
        for (token, value) in replacements {
            result = result.replace(token, &value);
        }
        result
    }

    pub fn render(&self, message: &Message) -> String {
        let prefix = match message.kind {
            LoggerType::Error => "[E]",
            LoggerType::Warn => "[W]",
            LoggerType::Info => "[I]",
            LoggerType::Debug => "[D]",
        };
        let space = " ".repeat(
            self.config
                .label
                .as_ref()
                .and_then(|label| label.margin)
                .unwrap_or(1),
        );
        let mut indent = 3 + space.len();
        let mut output = String::new();
        if let Some(template) = &self.config.show_time
            && !template.is_empty()
        {
            indent += template.len();
            let time = Self::template_time(template, message.ts);
            output.push_str(&LoggerFormat::color(Some(self.config.colors), 8, time, ""));
        }
        let code = LoggerFormat::code(&message.name, Some(self.config.colors));
        let label = LoggerFormat::color(Some(self.config.colors), code, &message.name, ";1");
        let width = self
            .config
            .label
            .as_ref()
            .and_then(|label| label.width)
            .unwrap_or(0);
        let pad_length = width + label.len().saturating_sub(message.name.len());
        let padded = if matches!(
            self.config.label.as_ref().map(|label| label.align),
            Some(LabelAlign::Right)
        ) {
            format!("{label:>pad_length$}")
        } else {
            format!("{label:<pad_length$}")
        };
        if matches!(
            self.config.label.as_ref().map(|label| label.align),
            Some(LabelAlign::Right)
        ) {
            output.push_str(&padded);
            output.push_str(&space);
            output.push_str(prefix);
            output.push_str(&space);
            indent += width + space.len();
        } else {
            output.push_str(prefix);
            output.push_str(&space);
            output.push_str(&padded);
            output.push_str(&space);
        }
        let body = LoggerFormat::format(self, message);
        output.push_str(&body.replace('\n', &format!("\n{}", " ".repeat(indent))));
        let mut timestamp = self.timestamp.lock().expect("console poisoned");
        if self.config.show_diff
            && let Some(previous) = *timestamp
        {
            let diff = message.ts.saturating_sub(previous);
            let text = format!(
                " +{}",
                dsh_vendor_cosmokit::units::u101a::time::format(diff)
            );
            output.push_str(&LoggerFormat::color(
                Some(self.config.colors),
                code,
                text,
                "",
            ));
        }
        *timestamp = Some(message.ts);
        output
    }
}

impl Exporter for ConsoleExporter {
    fn colors(&self) -> Option<u8> {
        Some(self.config.colors)
    }
    fn max_length(&self) -> usize {
        self.config.max_length
    }

    fn level_for(&self, name: &str) -> Option<u8> {
        self.config
            .levels
            .get(name)
            .or_else(|| self.config.levels.get("default"))
            .copied()
    }
    fn export(&self, message: &Message) {
        (self.sink)(&self.render(message))
    }

    fn format_value(&self, value: &Value, object: bool) -> Option<String> {
        if object || value.is_object() || value.is_array() {
            Some(dsh_prelude::serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into()))
        } else {
            Some(
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(args: Vec<Value>) -> Message {
        Message {
            sn: 1,
            ts: 0,
            name: "test".into(),
            kind: LoggerType::Info,
            level: 2,
            args,
            fiber: None,
        }
    }

    #[test]
    fn renders_prefix_label_and_multiline_indent() {
        let exporter = ConsoleExporter::new(
            ConsoleConfig {
                show_time: None,
                ..Default::default()
            },
            stdout_sink(),
        );
        let output = exporter.render(&message(vec![Value::String("a\nb".into())]));
        assert!(output.starts_with("[I] test a\n"));
        let continuation = output.lines().nth(1).unwrap();
        assert!(continuation.starts_with(char::is_whitespace) && continuation.ends_with("b"));
    }

    #[test]
    fn time_template_uses_upstream_tokens() {
        assert_eq!(
            ConsoleExporter::template_time("yyyy-MM-dd hh:mm:ss", 0).len(),
            19
        );
    }
}
