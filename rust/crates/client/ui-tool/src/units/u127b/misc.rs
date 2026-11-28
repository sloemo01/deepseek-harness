//! Small pure card models and localized primitive-label adapters.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::units::u127a::{self, AutoReviewDenial, ToolCallBlock};

use super::cards::recorded_absolute_path;
use super::types::{Translate, display_path, is_absolute_workspace_path, tr, tr_args};

/// One answered question in an ask-user transcript card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnsweredQuestionCardItem {
    /// Question id.
    pub id: String,
    /// Question text.
    pub question: String,
    /// Selected answers.
    pub answers: Vec<String>,
}

/// One unanswered question in an ask-user transcript card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnansweredQuestionCardItem {
    /// Question id.
    pub id: String,
    /// Question text.
    pub question: String,
}

/// Validated, localized data rendered by the ask-user transcript card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AskQuestionCardModel {
    /// Answered questions plus the skipped-answer label.
    Answered {
        /// Questions.
        questions: Vec<AnsweredQuestionCardItem>,
        /// Localized skipped label.
        skipped_label: String,
    },
    /// Unanswered questions plus the outcome verdict.
    Unanswered {
        /// Questions.
        questions: Vec<UnansweredQuestionCardItem>,
        /// Localized verdict.
        verdict: String,
    },
}

/// Localized copy that replaces ordinary failed-call output for an Auto denial.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutoReviewDenialPresentation {
    /// Collapsed row summary.
    pub summary: String,
    /// Expanded output.
    pub output: String,
}

fn collapse_line_breaks(text: &str) -> String {
    let mut out = String::new();
    let mut in_breaks = false;
    for ch in text.chars() {
        if matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
            if !in_breaks {
                out.push(' ');
            }
            in_breaks = true;
        } else {
            out.push(ch);
            in_breaks = false;
        }
    }
    out
}

/// Normalize only user-visible copy; durable errors keep the raw reason.
pub fn normalize_auto_review_reason(reason: Option<&str>) -> Option<String> {
    let normalized = collapse_line_breaks(reason?.trim());
    (!normalized.is_empty()).then_some(normalized)
}

/// Resolve the collapsed identity and expanded output line.
pub fn localize_auto_review_denial(
    denial: &AutoReviewDenial,
    t: &Translate,
) -> AutoReviewDenialPresentation {
    let reason = normalize_auto_review_reason(denial.reason.as_deref())
        .unwrap_or_else(|| tr(t, "tool.autoReviewReasonFallback"));
    AutoReviewDenialPresentation {
        summary: tr(t, "tool.autoReviewRejected"),
        output: tr_args(t, "tool.autoReviewNotExecuted", &[("reason", reason)]),
    }
}

/// The Office row's tool title, path summary, and openable input.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OfficeRowModel {
    /// Locale title key.
    pub title_key: &'static str,
    /// Input plus output format summary.
    pub summary: String,
    /// Openable absolute input path.
    pub file_path: Option<String>,
}

fn complete_text(block: &ToolCallBlock, key: &str) -> Option<String> {
    let value = if block.args().complete(key) {
        block.args().text(key)
    } else {
        None
    }?;
    (!value.is_empty() && block.args().complete(key)).then_some(value)
}

fn office_title_key(tool_name: &str) -> &'static str {
    match tool_name {
        "office_render" => "tool.title.officeRender",
        "office_convert" => "tool.title.officeConvert",
        "office_recalculate" => "tool.title.officeRecalculate",
        _ => "tool.title.generic",
    }
}

/// Derive an Office row from wire values.
pub fn office_row_model(
    tool_name: &str,
    block: &ToolCallBlock,
    cwd: Option<&str>,
    home: Option<&str>,
) -> OfficeRowModel {
    let title_key = office_title_key(tool_name);
    let input = complete_text(block, "input");
    let format = if tool_name == "office_render" {
        None
    } else {
        complete_text(block, "format")
    };
    let summary = match (&input, &format) {
        (Some(input), Some(format)) => format!("{} → {format}", display_path(input, cwd, home)),
        (Some(input), None) => display_path(input, cwd, home),
        _ => String::new(),
    };
    let recorded = match block {
        ToolCallBlock::Result(result) => recorded_absolute_path(result.meta.as_ref(), "path"),
        _ => None,
    };
    let file_path = recorded.or_else(|| {
        input
            .as_deref()
            .filter(|input| is_absolute_workspace_path(input))
            .map(str::to_string)
    });
    OfficeRowModel {
        title_key,
        summary,
        file_path,
    }
}

/// Localized shared code-card toolbar labels.
#[derive(Clone)]
pub struct CodeToolbarLabels {
    /// Language fallback label.
    pub code_label: String,
    /// Wrap action.
    pub wrap_label: String,
    /// Unwrap action.
    pub unwrap_label: String,
}

/// Localize the shared code-card toolbar.
pub fn code_toolbar_labels(t: &Translate) -> CodeToolbarLabels {
    CodeToolbarLabels {
        code_label: tr(t, "codeBlock.title"),
        wrap_label: tr(t, "codeBlock.wrap"),
        unwrap_label: tr(t, "codeBlock.unwrap"),
    }
}

/// Localized Markdown code-block chrome.
#[derive(Clone)]
pub struct MarkdownCodeLabels {
    /// Copy label.
    pub copy_label: String,
    /// Copied label.
    pub copied_label: String,
    /// Toolbar labels.
    pub toolbar_labels: CodeToolbarLabels,
}

/// Localized Markdown chrome labels.
#[derive(Clone)]
pub struct MarkdownLabels {
    /// Code chrome.
    pub code: MarkdownCodeLabels,
    /// Footnote section label.
    pub footnotes: String,
}

/// Build localized Markdown chrome labels.
pub fn markdown_labels(t: &Translate) -> MarkdownLabels {
    MarkdownLabels {
        code: MarkdownCodeLabels {
            copy_label: tr(t, "copy"),
            copied_label: tr(t, "copied"),
            toolbar_labels: code_toolbar_labels(t),
        },
        footnotes: tr(t, "markdown.footnotes"),
    }
}

type CountLabel = Rc<dyn Fn(usize) -> String>;

/// Diff-card chrome labels.
#[derive(Clone)]
pub struct DiffBlockLabels {
    /// Language fallback label.
    pub code_label: String,
    /// Wrap action.
    pub wrap_label: String,
    /// Unwrap action.
    pub unwrap_label: String,
    /// Copy label.
    pub copy: String,
    /// Copied label.
    pub copied: String,
    /// Collapse accessibility label.
    pub collapse_aria: String,
    /// Expand accessibility label.
    pub expand_aria: CountLabel,
    /// Collapse label.
    pub collapse: String,
    /// Expand label.
    pub expand: CountLabel,
}

fn count_closure(t: &Translate, key: &'static str) -> CountLabel {
    let t = t.clone();
    Rc::new(move |count| {
        let mut args = BTreeMap::new();
        args.insert("count".to_string(), count.to_string());
        t(key, &args)
    })
}

/// Build localized diff-card chrome labels.
pub fn diff_block_labels(t: &Translate) -> DiffBlockLabels {
    let toolbar = code_toolbar_labels(t);
    DiffBlockLabels {
        code_label: toolbar.code_label,
        wrap_label: toolbar.wrap_label,
        unwrap_label: toolbar.unwrap_label,
        copy: tr(t, "copy"),
        copied: tr(t, "copied"),
        collapse_aria: tr(t, "diff.collapseAria"),
        expand_aria: count_closure(t, "diff.expandAria"),
        collapse: tr(t, "collapse"),
        expand: count_closure(t, "diff.expandRest"),
    }
}

/// Read-card chrome labels.
#[derive(Clone)]
pub struct ReadBlockLabels {
    /// Language fallback label.
    pub code_label: String,
    /// Wrap action.
    pub wrap_label: String,
    /// Unwrap action.
    pub unwrap_label: String,
    /// Window summary.
    pub window: Rc<dyn Fn(usize, usize) -> String>,
    /// Copy label.
    pub copy: String,
    /// Copied label.
    pub copied: String,
    /// Collapse accessibility label.
    pub collapse_aria: String,
    /// Expand accessibility label.
    pub expand_aria: CountLabel,
    /// Collapse label.
    pub collapse: String,
    /// Expand label.
    pub expand: CountLabel,
}

/// Build localized read-card chrome labels.
pub fn read_block_labels(t: &Translate) -> ReadBlockLabels {
    let window_t = t.clone();
    let toolbar = code_toolbar_labels(t);
    ReadBlockLabels {
        code_label: toolbar.code_label,
        wrap_label: toolbar.wrap_label,
        unwrap_label: toolbar.unwrap_label,
        window: Rc::new(move |shown, total| {
            let mut args = BTreeMap::new();
            args.insert("shown".into(), shown.to_string());
            args.insert("total".into(), total.to_string());
            window_t("read.window", &args)
        }),
        copy: tr(t, "copy"),
        copied: tr(t, "copied"),
        collapse_aria: tr(t, "read.collapseAria"),
        expand_aria: count_closure(t, "read.expandAria"),
        collapse: tr(t, "collapse"),
        expand: count_closure(t, "read.expandRest"),
    }
}

/// Search-card chrome labels.
#[derive(Clone)]
pub struct SearchBlockLabels {
    /// Paths summary.
    pub paths_summary: Rc<dyn Fn(usize, usize, bool) -> String>,
    /// Matches summary.
    pub matches_summary: Rc<dyn Fn(usize, usize, usize, bool) -> String>,
    /// Copy label.
    pub copy: String,
    /// Copied label.
    pub copied: String,
    /// Empty state.
    pub no_results: String,
    /// Collapse accessibility label.
    pub collapse_aria: String,
    /// Expand accessibility label.
    pub expand_aria: CountLabel,
    /// Collapse label.
    pub collapse: String,
    /// Expand label.
    pub expand: CountLabel,
}

/// Build localized search-card chrome labels.
pub fn search_block_labels(t: &Translate) -> SearchBlockLabels {
    let paths_t = t.clone();
    let matches_t = t.clone();
    SearchBlockLabels {
        paths_summary: Rc::new(move |shown, total, truncated| {
            let mut args = BTreeMap::new();
            args.insert("shown".into(), shown.to_string());
            args.insert("total".into(), total.to_string());
            paths_t(
                if truncated {
                    "search.paths.truncated"
                } else {
                    "search.paths"
                },
                &args,
            )
        }),
        matches_summary: Rc::new(move |shown, total, files, truncated| {
            let mut args = BTreeMap::new();
            args.insert("shown".into(), shown.to_string());
            args.insert("total".into(), total.to_string());
            args.insert("files".into(), files.to_string());
            matches_t(
                if truncated {
                    "search.matches.truncated"
                } else {
                    "search.matches"
                },
                &args,
            )
        }),
        copy: tr(t, "copy"),
        copied: tr(t, "copied"),
        no_results: tr(t, "search.noResults"),
        collapse_aria: tr(t, "search.collapseAria"),
        expand_aria: count_closure(t, "search.expandAria"),
        collapse: tr(t, "collapse"),
        expand: count_closure(t, "search.expandRest"),
    }
}

/// Web-card chrome labels.
#[derive(Clone)]
pub struct WebBlockLabels {
    /// Empty state.
    pub no_results: String,
    /// Truncated source notice.
    pub sources_truncated: String,
    /// HTTP label.
    pub http: String,
    /// Truncated content notice.
    pub content_truncated: String,
    /// Markdown chrome.
    pub markdown: MarkdownLabels,
}

/// Build localized web-card chrome labels.
pub fn web_block_labels(t: &Translate) -> WebBlockLabels {
    WebBlockLabels {
        no_results: tr(t, "web.noResults"),
        sources_truncated: tr(t, "web.sourcesTruncated"),
        http: tr(t, "web.http"),
        content_truncated: tr(t, "web.contentTruncated"),
        markdown: markdown_labels(t),
    }
}

/// Parse the call head paired with one immutable block.
pub fn parsed_tool_call(block: &ToolCallBlock) -> Option<u127a::ParsedToolCall> {
    u127a::parsed_tool_call(block)
}

/// Read the exact single text block consumed by first-party card derivations.
pub fn single_result_text(block: &u127a::ToolResultNode) -> Option<&str> {
    u127a::single_result_text(block)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn translator() -> Translate {
        Rc::new(|key: &str, args: &BTreeMap<String, String>| {
            if key == "tool.autoReviewNotExecuted" {
                format!("not executed: {}", args.get("reason").unwrap())
            } else {
                key.to_string()
            }
        })
    }

    #[test]
    fn normalizes_auto_review_reasons() {
        assert_eq!(
            normalize_auto_review_reason(Some("  first\r\n\nsecond\u{2028}\u{2029}third  ")),
            Some("first second third".into())
        );
        assert_eq!(normalize_auto_review_reason(Some(" \r\n\u{2028} ")), None);
        assert_eq!(normalize_auto_review_reason(None), None);
        let presentation =
            localize_auto_review_denial(&AutoReviewDenial { reason: None }, &translator());
        assert_eq!(presentation.summary, "tool.autoReviewRejected");
        assert_eq!(
            presentation.output,
            "not executed: tool.autoReviewReasonFallback"
        );
    }
}
