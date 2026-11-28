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
    collections::HashMap,
    io::Write,
    sync::{Arc, Mutex},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleConfig {
    pub colors: u8,
    pub show_time: Option<String>,
    pub show_diff: bool,
    pub max_length: usize,
    pub indent: usize,
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self {
            colors: 0,
            show_time: Some("yyyy-MM-dd hh:mm:ss ".into()),
            show_diff: false,
            max_length: 10240,
            indent: 2,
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
    last: Mutex<HashMap<String, i64>>,
}

impl ConsoleExporter {
    pub fn new(config: ConsoleConfig, sink: ConsoleSink) -> Self {
        Self {
            config,
            sink,
            last: Mutex::new(HashMap::new()),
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

    fn label(&self, message: &Message) -> String {
        let code = LoggerFormat::code(&message.name, Some(self.config.colors));
        LoggerFormat::color(Some(self.config.colors), code, &message.name, "")
    }

    pub fn render(&self, message: &Message) -> String {
        let first = match message.kind {
            LoggerType::Error => 'E',
            LoggerType::Warn => 'W',
            LoggerType::Info => 'I',
            LoggerType::Debug => 'D',
        };
        let mut prefix = format!("[{first}]");
        if let Some(template) = &self.config.show_time {
            prefix.push_str(&Self::template_time(template, message.ts));
        }
        let label = self.label(message);
        if !label.is_empty() {
            prefix.push_str(&label);
            prefix.push(' ');
        }
        let body = LoggerFormat::format(self, message);
        let indent = " ".repeat(prefix.len().max(self.config.indent));
        let mut rendered = String::new();
        for (index, line) in body.lines().enumerate() {
            if index == 0 {
                rendered.push_str(&prefix);
                rendered.push_str(line);
            } else {
                rendered.push('\n');
                rendered.push_str(&indent);
                rendered.push_str(line);
            }
        }
        if self.config.show_diff {
            let mut last = self.last.lock().expect("console poisoned");
            if let Some(previous) = last.insert(message.name.clone(), message.ts) {
                let diff = message.ts.saturating_sub(previous);
                rendered.push_str(&format!(" +{diff}ms"));
            }
        }
        rendered
    }
}

impl Exporter for ConsoleExporter {
    fn colors(&self) -> Option<u8> {
        Some(self.config.colors)
    }
    fn max_length(&self) -> usize {
        self.config.max_length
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
        assert!(output.starts_with("[I]test a\n"));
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
