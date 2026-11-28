//! Semantic row construction for `StatsTable.tsx`.
//!
//! This module is a node-for-node migration of the oracle's React render
//! helpers. It returns the platform-neutral [`UiNode`] tree; GPUI interaction
//! and drawing are isolated in `view.rs`.

use super::format::{
    DASH, format_chars, format_clock, format_date_time, format_date_time_ms,
    format_date_time_short, format_ms, format_step_clock, format_tokens, format_tokens_delta,
    format_tokens_short,
};
use super::logic::{
    CALL_LIMIT, CODE_LINE_LIMIT, CopyStatus, IMAGE_PREVIEW_DELAY_MS, STEP_GAP_MIN_MS, STEP_LIMIT,
    StatsTranslate, answer_preview_line, call_clipboard_value, call_groups, call_meta,
    context_deltas, event_detail, event_label, event_side_label, file_content_of, image_name,
    line_class, line_diff, metrics_cells, pretty_arguments, step_gaps, steps_of, text_lines,
    time_breakdown, tone_class, tool_stat, tr, translate_params, trigger_body_of, trigger_label_of,
};
use super::model::{
    MetricsValues, NumericColumn, StatsCall, StatsCompactionMetrics, StatsEventMetrics,
    StatsStepMetrics, StatsToolCount, StatsTotals, StatsTurnMetrics, StepListMode, StepViewPatch,
    StepViewState, TOTAL_COLUMNS, TimeState, finite, turn_context,
};
use super::tree::{UiAction, UiElement, UiNode, UiTag};
use std::collections::BTreeMap;

fn empty_params() -> BTreeMap<String, String> {
    BTreeMap::new()
}

fn text(text: impl Into<String>) -> UiNode {
    UiNode::text(text)
}

fn el(tag: UiTag, classes: &[&str], children: Vec<UiNode>) -> UiNode {
    UiNode::el(tag, classes, children)
}

fn fragment(children: Vec<UiNode>) -> UiNode {
    UiNode::fragment(children)
}

fn span(classes: &[&str], children: Vec<UiNode>) -> UiNode {
    el(UiTag::Span, classes, children)
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn strip_read_line_number(line: &str) -> String {
    let mut index = 0usize;
    for (offset, ch) in line.char_indices() {
        if ch.is_whitespace() {
            index = offset + ch.len_utf8();
        } else {
            break;
        }
    }
    let digits_start = index;
    while let Some(ch) = line[index..].chars().next() {
        if !ch.is_ascii_digit() {
            break;
        }
        index += ch.len_utf8();
    }
    if index == digits_start || !line[index..].starts_with(':') {
        return line.to_owned();
    }
    index += 1;
    if let Some(ch) = line[index..].chars().next() {
        if ch.is_whitespace() {
            index += ch.len_utf8();
        }
    }
    line[index..].to_owned()
}

/// Code block: monospaced lines, capped at CODE_LINE_LIMIT rows.
pub fn code_block(lines: &[super::logic::CodeLine], t: &StatsTranslate, wrap: bool) -> UiNode {
    let shown_count = lines.len().min(CODE_LINE_LIMIT);
    let mut children = Vec::new();
    for line in &lines[..shown_count] {
        let body = if line.sign == super::logic::CodeSign::Context {
            line.text.clone()
        } else {
            format!("{} {}", line.sign.as_char(), line.text)
        };
        children.push(span(&[line_class(line.sign)], vec![text(body)]));
    }
    if shown_count < lines.len() {
        children.push(span(
            &["blockEmpty"],
            vec![text(tr(
                t,
                "detail.lineCap",
                &translate_params([
                    ("shown", format_tokens(Some(shown_count as f64))),
                    ("total", format_tokens(Some(lines.len() as f64))),
                ]),
            ))],
        ));
    }
    let classes = if wrap {
        vec!["code", "codeWrap"]
    } else {
        vec!["code"]
    };
    el(UiTag::Pre, &classes, children)
}

/// Body of one tool call: raw arguments, a line diff, a file, or result text.
pub fn call_body(call: &StatsCall, t: &StatsTranslate, wrap: bool, raw: bool) -> UiNode {
    if raw && call.args.is_some() {
        return fragment(vec![
            el(
                UiTag::Div,
                &["blockSub"],
                vec![text(tr(t, "detail.args", &empty_params()))],
            ),
            code_block(
                &text_lines(&pretty_arguments(call.args.as_deref().unwrap_or(""))),
                t,
                true,
            ),
        ]);
    }
    let edited = matches!(call.name.as_deref(), Some("edit" | "write" | "apply_patch"));
    if edited {
        let rows = line_diff(call.before.as_deref(), call.after.as_deref());
        if !rows.is_empty() {
            return fragment(vec![
                el(
                    UiTag::Div,
                    &["blockSub"],
                    vec![text(tr(t, "detail.diff", &empty_params()))],
                ),
                code_block(&rows, t, wrap),
            ]);
        }
    }
    let file = if call.name.as_deref() == Some("read") {
        file_content_of(call.text.as_deref())
    } else {
        None
    };
    if let Some(file) = file {
        let lines: Vec<super::logic::CodeLine> = file
            .body
            .split('\n')
            .map(|line| super::logic::CodeLine {
                sign: super::logic::CodeSign::Context,
                text: strip_read_line_number(line),
            })
            .collect();
        let heading = format!(
            "{} · {}",
            file.path
                .unwrap_or_else(|| tr(t, "detail.file", &empty_params())),
            tr(
                t,
                "detail.lines",
                &translate_params([("lines", format_tokens(Some(lines.len() as f64)))])
            )
        );
        return fragment(vec![
            el(UiTag::Div, &["blockSub"], vec![text(heading)]),
            code_block(&lines, t, wrap),
        ]);
    }
    let Some(call_text) = call.text.as_deref() else {
        return el(
            UiTag::Div,
            &["blockEmpty"],
            vec![text(tr(t, "detail.emptyBody", &empty_params()))],
        );
    };
    let mut children = Vec::new();
    if call.truncated {
        children.push(el(
            UiTag::Div,
            &["blockSub"],
            vec![text(tr(
                t,
                "detail.truncated",
                &translate_params([("chars", format_tokens(Some(utf16_len(call_text) as f64)))]),
            ))],
        ));
    }
    children.push(code_block(&text_lines(call_text), t, wrap));
    fragment(children)
}

/// Clipboard button semantic node. The GPUI adapter replaces the idle label
/// with the copy outcome while COPY_FEEDBACK_MS is active.
pub fn copy_button(key: &str, clipboard_value: &str, t: &StatsTranslate) -> UiNode {
    UiElement::new(UiTag::Button)
        .class("copy")
        .title(tr(t, "detail.copy.title", &empty_params()))
        .action(UiAction::Copy {
            key: key.to_owned(),
            value: clipboard_value.to_owned(),
        })
        .stop_propagation()
        .text(CopyStatus::Idle.label(t))
        .into()
}

/// One tool call's accordion block: head metadata plus the selected body.
pub fn call_block(
    turn: u64,
    step: u64,
    call: &StatsCall,
    t: &StatsTranslate,
    wrap: bool,
    raw: bool,
) -> UiNode {
    let meta = call_meta(call, t);
    let clipboard_value = call_clipboard_value(call, raw);
    let mut head = Vec::new();
    head.push(span(
        &["toolName", &tone_class(call.name.as_deref())],
        vec![text(call.name.clone().unwrap_or_else(|| "?".to_owned()))],
    ));
    if let Some(hint) = &call.hint {
        head.push(span(&["blockHint"], vec![text(format!(" {hint}"))]));
    }
    if !meta.is_empty() {
        head.push(span(
            &["blockMeta"],
            vec![text(format!(" · {}", meta.join(" · ")))],
        ));
    }
    if call.error {
        head.push(
            UiElement::new(UiTag::Span)
                .class("failPill")
                .title(tr(
                    t,
                    "tool.failed.title",
                    &translate_params([("count", "1".to_owned())]),
                ))
                .text(tr(
                    t,
                    "tool.failed",
                    &translate_params([("count", "1".to_owned())]),
                ))
                .into(),
        );
    }
    if call.args.is_some() {
        head.push(
            UiElement::new(UiTag::Button)
                .class(if raw { "chipOn" } else { "chip" })
                .title(tr(t, "detail.raw.title", &empty_params()))
                .aria_pressed(raw)
                .action(UiAction::ToggleRaw {
                    turn,
                    step,
                    call_id: call.call_id.clone(),
                })
                .stop_propagation()
                .text("{}")
                .into(),
        );
    }
    if !clipboard_value.is_empty() {
        head.push(copy_button(
            &format!("{turn}:{step}:{}", call.call_id),
            &clipboard_value,
            t,
        ));
    }
    el(
        UiTag::Div,
        &["block"],
        vec![
            el(UiTag::Div, &["blockHead"], head),
            call_body(call, t, wrap, raw),
        ],
    )
}

/// Scope markers: running/interrupted/unsettled, retries, and cache misses.
pub fn scope_markers(value: super::model::ScopeState, t: &StatsTranslate) -> UiNode {
    let mut nodes = Vec::new();
    if value.running {
        nodes.push(span(
            &["stateRunning"],
            vec![text(tr(t, "state.running", &empty_params()))],
        ));
    }
    if !value.running && value.interrupted {
        nodes.push(span(
            &["stateWarn"],
            vec![text(tr(t, "state.interrupted", &empty_params()))],
        ));
    }
    if !value.running && !value.interrupted && value.aborted {
        nodes.push(
            UiElement::new(UiTag::Span)
                .class("stateMuted")
                .title(tr(t, "state.aborted.title", &empty_params()))
                .text(tr(t, "state.aborted", &empty_params()))
                .into(),
        );
    }
    if value.retries > 0 {
        nodes.push(span(
            &["stateWarn"],
            vec![text(tr(
                t,
                "did.retry",
                &translate_params([("count", value.retries.to_string())]),
            ))],
        ));
    }
    if finite(value.cache_hit).is_some_and(|cache_hit| cache_hit < 0.5) {
        nodes.push(
            UiElement::new(UiTag::Span)
                .class("stateWarn")
                .title(tr(t, "state.cacheMiss.title", &empty_params()))
                .text(tr(t, "state.cacheMiss", &empty_params()))
                .into(),
        );
    }
    fragment(nodes)
}

/// Tool pill with its tone dot and call count.
pub fn tool_pill(item: &StatsToolCount, t: &StatsTranslate) -> UiNode {
    UiElement::new(UiTag::Span)
        .class("pill")
        .title(tr(
            t,
            "did.title",
            &translate_params([
                ("calls", item.count.to_string()),
                ("tools", item.name.clone()),
            ]),
        ))
        .children([
            span(&["dot", &tone_class(Some(&item.name))], Vec::new()),
            text(format!("{} ×{}", item.name, item.count)),
        ])
        .into()
}

/// Turn tool composition bar: one growing segment per tool, ordered by count.
pub fn mix_bar(tools: &[StatsToolCount]) -> UiNode {
    el(
        UiTag::Div,
        &["mix"],
        tools
            .iter()
            .map(|item| {
                UiElement::new(UiTag::Span)
                    .key(item.name.clone())
                    .classes(["mixSegment", &tone_class(Some(&item.name))])
                    .flex_grow(item.count as f64)
                    .into()
            })
            .collect(),
    )
}

/// Numeric cells after the context column.
pub fn metric_cells_node(cells: &[super::model::MetricCell], class_name: Option<&str>) -> UiNode {
    cells
        .iter()
        .filter(|cell| cell.name != NumericColumn::Context)
        .map(|cell| {
            let mut td = UiElement::new(UiTag::Td)
                .key(format!("{:?}", cell.name))
                .classes(class_name.into_iter())
                .text(cell.text.clone());
            if !cell.title.is_empty() {
                td = td.title(cell.title.clone());
            }
            td.into()
        })
        .collect::<Vec<_>>()
        .into()
}

impl From<Vec<UiNode>> for UiNode {
    fn from(children: Vec<UiNode>) -> Self {
        UiNode::Fragment(children)
    }
}

/// Context column: the last measured prompt size of the row.
pub fn context_cell(value: Option<f64>, class_name: Option<&str>, delta: Option<f64>) -> UiNode {
    let mut children = vec![span(&["num"], vec![text(format_tokens_short(value))])];
    if let Some(delta) = finite(delta).filter(|delta| *delta != 0.0) {
        children.push(span(
            &[
                "numDelta",
                if delta > 0.0 { "deltaUp" } else { "deltaDown" },
            ],
            vec![text(format_tokens_delta(Some(delta)))],
        ));
    }
    el(
        UiTag::Td,
        class_name.into_iter().collect::<Vec<_>>().as_slice(),
        children,
    )
}

/// Time-composition cell: four stacked segments plus the measured total.
pub fn time_cell(
    value: &TimeState,
    scale: f64,
    gap: Option<f64>,
    class_name: Option<&str>,
    track_class: Option<&str>,
    now: f64,
    t: &StatsTranslate,
) -> UiNode {
    let breakdown = time_breakdown(value, scale, gap, now, t);
    if breakdown.total.is_none() {
        return UiElement::new(UiTag::Td)
            .classes(class_name.into_iter())
            .title(tr(t, "unknown", &empty_params()))
            .child(span(&["timeValue"], vec![text(DASH)]))
            .into();
    }
    let mut segments = Vec::new();
    for (name, amount) in [
        ("barTtft", breakdown.ttft),
        ("barDecode", breakdown.decode),
        ("barTool", breakdown.tool),
        ("barRest", breakdown.rest),
    ] {
        if amount > 0.0 {
            segments.push(
                UiElement::new(UiTag::Span)
                    .classes(["barSegment", name])
                    .flex_grow(amount)
                    .into(),
            );
        }
    }
    let track_classes = track_class.into_iter().collect::<Vec<_>>();
    UiElement::new(UiTag::Td)
        .classes(class_name.into_iter())
        .title(breakdown.tooltip_parts.join(" · "))
        .child(el(
            UiTag::Div,
            &["timeWrap"],
            vec![
                el(
                    UiTag::Div,
                    &track_classes,
                    vec![
                        UiElement::new(UiTag::Div)
                            .class("barFill")
                            .width_percent((breakdown.share * 100.0).round() as i64)
                            .children(segments)
                            .into(),
                    ],
                ),
                span(
                    &[if breakdown.running {
                        "timeRunning"
                    } else {
                        "timeValue"
                    }],
                    vec![text(breakdown.display)],
                ),
            ],
        ))
        .into()
}

/// Bottom row summing the turns loaded in the current window.
pub fn totals_row(totals: &StatsTotals, full: bool, t: &StatsTranslate, now: f64) -> UiNode {
    let cells = metrics_cells(&MetricsValues::from(totals), t);
    let value = TimeState {
        running: false,
        start_time: None,
        wall: totals.wall,
        ttft: totals.ttft,
        model: totals.model,
        tool: totals.tool,
        tool_wall: totals.tool_wall,
    };
    UiElement::new(UiTag::Tr)
        .class("totalsRow")
        .title(tr(
            t,
            if full {
                "totals.full.title"
            } else {
                "totals.window.title"
            },
            &empty_params(),
        ))
        .children([
            UiElement::new(UiTag::Td)
                .class("totalsLabel")
                .col_span(2)
                .children([
                    span(
                        &["totalsTitle"],
                        vec![text(tr(
                            t,
                            if full { "totals.full" } else { "totals.window" },
                            &empty_params(),
                        ))],
                    ),
                    span(
                        &["totalsMeta"],
                        vec![text(format!(
                            " · {}",
                            tr(
                                t,
                                "summary",
                                &translate_params([
                                    ("turns", totals.turn_count.to_string()),
                                    ("steps", totals.step_count.to_string()),
                                ]),
                            )
                        ))],
                    ),
                ])
                .into(),
            el(UiTag::Td, &["turnMetric"], Vec::new()),
            context_cell(totals.context, Some("turnMetric"), None),
            metric_cells_node(&cells, Some("turnMetric")),
            time_cell(
                &value,
                totals.wall.unwrap_or(0.0),
                None,
                Some("turnMetric"),
                Some("barTurn"),
                now,
                t,
            ),
        ])
        .into()
}

fn image_count_label(count: usize, t: &StatsTranslate) -> String {
    tr(
        t,
        "turn.images",
        &translate_params([("count", count.to_string())]),
    )
}

/// Semantic image pill and hover preview. URLs are deliberately resolved by the
/// host image-cache hook in the GPUI adapter, not by durable prompt state.
pub fn image_prompt_pill(
    turn: u64,
    images: &[super::model::ImageAttachmentRef],
    t: &StatsTranslate,
) -> UiNode {
    let count = images.len();
    let thumbs = images
        .iter()
        .enumerate()
        .map(|(offset, attachment)| {
            let index = offset + 1;
            let name = image_name(attachment, index, count, t);
            UiElement::new(UiTag::Button)
                .class("imageThumb")
                .aria_label(tr(
                    t,
                    "imagePreview.open",
                    &translate_params([("index", index.to_string()), ("count", count.to_string())]),
                ))
                .title(tr(
                    t,
                    "imagePreview.open",
                    &translate_params([("index", index.to_string()), ("count", count.to_string())]),
                ))
                .action(UiAction::OpenImage {
                    attachment_id: attachment.attachment_id.clone(),
                    index,
                    count,
                })
                .stop_propagation()
                .child(
                    UiElement::new(UiTag::Img)
                        .alt(name)
                        .src("")
                        .data("attachment-id", attachment.attachment_id.clone())
                        .into(),
                )
                .into()
        })
        .collect::<Vec<UiNode>>();
    let mut preview = UiElement::new(UiTag::Div)
        .class("imagePreview")
        .role("group")
        .aria_label(tr(t, "imagePreview.dialog", &empty_params()));
    if count == 1 {
        preview = preview.data("single", "true");
    }
    let preview = preview.children(thumbs);
    let anchor = UiElement::new(UiTag::Button)
        .classes(["triggerPill", "imagePill"])
        .data("state", "idle")
        .title(tr(t, "imagePreview.hint", &empty_params()))
        .action(
            images
                .first()
                .map_or(UiAction::Activate, |first| UiAction::OpenImage {
                    attachment_id: first.attachment_id.clone(),
                    index: 1,
                    count,
                }),
        )
        .stop_propagation()
        .text(image_count_label(count, t));
    let _ = turn;
    let _ = IMAGE_PREVIEW_DELAY_MS;
    UiElement::new(UiTag::HoverCard)
        .children([anchor.into(), preview.into()])
        .into()
}

/// Prompt column: the turn's user question, clipped with the full text in the title.
pub fn prompt_cell(
    turn: &StatsTurnMetrics,
    t: &StatsTranslate,
    class_name: Option<&str>,
) -> UiNode {
    let images = &turn.prompt_images;
    let pill = (!images.is_empty()).then(|| image_prompt_pill(turn.turn, images, t));
    let source = turn.prompt_source.as_deref();
    if source.is_some_and(|source| source != "user") {
        let source = source.unwrap_or("");
        let raw = turn.prompt.as_deref().unwrap_or("");
        let base = trigger_label_of(raw, source, t);
        let label = turn
            .prompt_sender
            .as_ref()
            .map_or(base.clone(), |sender| format!("{base} · {sender}"));
        let body = trigger_body_of(raw);
        let mut content = vec![span(&["triggerPill"], vec![text(label.clone())])];
        if let Some(pill) = pill {
            content.push(pill);
        }
        if !body.is_empty() {
            content.push(span(&["promptText"], vec![text(body)]));
        }
        return UiElement::new(UiTag::Td)
            .classes(class_name.into_iter())
            .title(if raw.is_empty() {
                label
            } else {
                raw.to_owned()
            })
            .child(span(&["promptClip"], content))
            .into();
    }
    if turn.prompt.as_deref().unwrap_or("").is_empty() {
        if images.is_empty() {
            return el(
                UiTag::Td,
                class_name.into_iter().collect::<Vec<_>>().as_slice(),
                Vec::new(),
            );
        }
        return UiElement::new(UiTag::Td)
            .classes(class_name.into_iter())
            .title(image_count_label(images.len(), t))
            .children(pill)
            .into();
    }
    let prompt = turn.prompt.clone().unwrap_or_default();
    UiElement::new(UiTag::Td)
        .classes(class_name.into_iter())
        .title(prompt.clone())
        .child(span(&["promptText"], vec![text(prompt)]))
        .children(pill)
        .into()
}

fn answer_preview_node(answer: Option<&str>) -> Option<UiNode> {
    let line = answer_preview_line(answer)?;
    Some(
        UiElement::new(UiTag::Span)
            .class("answerPreview")
            .title(answer.unwrap_or("").to_owned())
            .text(format!(" · {line}"))
            .into(),
    )
}

/// Step did column: tool calls grouped by name and target, with output sizes.
pub fn step_did_cell(step: &StatsStepMetrics, t: &StatsTranslate) -> UiNode {
    let mut nodes = Vec::new();
    if step.tool_errors > 0 {
        nodes.push(
            UiElement::new(UiTag::Span)
                .class("failPill")
                .title(tr(
                    t,
                    "tool.failed.title",
                    &translate_params([("count", step.tool_errors.to_string())]),
                ))
                .text(tr(
                    t,
                    "tool.failed",
                    &translate_params([("count", step.tool_errors.to_string())]),
                ))
                .into(),
        );
    }
    if step.tools.is_empty() {
        let key = if step.running {
            "did.working"
        } else if step.aborted {
            "did.aborted"
        } else {
            "did.answer"
        };
        nodes.push(text(tr(t, key, &empty_params())));
        if let Some(preview) = answer_preview_node(step.answer.as_deref()) {
            nodes.push(preview);
        }
        return el(UiTag::Td, &["stepDid"], vec![span(&["didClip"], nodes)]);
    }
    let groups = call_groups(&step.calls);
    let shown = groups.iter().take(3).collect::<Vec<_>>();
    let mut shown_calls = 0usize;
    for (index, group) in shown.iter().enumerate() {
        shown_calls += group.calls.len();
        if index > 0 {
            nodes.push(span(&["didSep"], vec![text("·")]));
        }
        nodes.push(span(
            &["toolName", &tone_class(group.name.as_deref())],
            vec![text(group.name.clone().unwrap_or_else(|| "?".to_owned()))],
        ));
        if group.calls.len() > 1 {
            nodes.push(span(
                &["countBadge"],
                vec![text(format!("×{}", group.calls.len()))],
            ));
        }
        if let Some(hint) = &group.hint {
            nodes.push(span(&["didHint"], vec![text(format!(" {hint}"))]));
        }
        if let Some(name) = &group.name {
            for segment in tool_stat(name, &group.calls, t) {
                nodes.push(span(&[segment.class_name], vec![text(segment.text)]));
            }
        }
    }
    let total_calls = step.tools.iter().map(|item| item.count).sum::<u64>();
    if total_calls as usize > shown_calls {
        nodes.push(span(
            &["didHint"],
            vec![text(format!(
                " {}",
                tr(
                    t,
                    "did.rest",
                    &translate_params([(
                        "count",
                        (total_calls as usize - shown_calls).to_string()
                    )]),
                )
            ))],
        ));
    }
    el(UiTag::Td, &["stepDid"], vec![span(&["didClip"], nodes)])
}

/// Turn did column: tool pills, composition bar, and total tool output.
pub fn turn_did_cell(turn: &StatsTurnMetrics, t: &StatsTranslate) -> UiNode {
    if turn.tools.is_empty() {
        let key = if turn.running {
            "did.working"
        } else if turn.aborted {
            "did.aborted"
        } else {
            "did.answer"
        };
        let mut content = vec![text(tr(t, key, &empty_params()))];
        if let Some(preview) = answer_preview_node(turn.answer.as_deref()) {
            content.push(preview);
        }
        return UiElement::new(UiTag::Td)
            .class("turnDid")
            .maybe_title(turn.answer.clone())
            .child(span(&["didClip"], content))
            .into();
    }
    let total_calls = turn.tools.iter().map(|item| item.count).sum::<u64>();
    let shown = turn.tools.iter().take(3).collect::<Vec<_>>();
    let title = tr(
        t,
        "did.title",
        &translate_params([
            ("calls", total_calls.to_string()),
            (
                "tools",
                turn.tools
                    .iter()
                    .map(|item| format!("{} ×{}", item.name, item.count))
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
        ]),
    );
    let mut pills = Vec::new();
    if turn.tool_errors > 0 {
        pills.push(
            UiElement::new(UiTag::Span)
                .class("failPill")
                .title(tr(
                    t,
                    "tool.failed.title",
                    &translate_params([("count", turn.tool_errors.to_string())]),
                ))
                .text(tr(
                    t,
                    "tool.failed",
                    &translate_params([("count", turn.tool_errors.to_string())]),
                ))
                .into(),
        );
    }
    pills.extend(shown.iter().map(|item| tool_pill(item, t)));
    if turn.tools.len() > shown.len() {
        pills.push(span(
            &["pill", "pillMuted"],
            vec![text(tr(
                t,
                "did.more",
                &translate_params([("count", (turn.tools.len() - shown.len()).to_string())]),
            ))],
        ));
    }
    if turn.tool_output > 0.0 {
        pills.push(
            UiElement::new(UiTag::Span)
                .classes(["pill", "pillMuted"])
                .title(tr(
                    t,
                    "did.total",
                    &translate_params([("chars", format_tokens(Some(turn.tool_output)))]),
                ))
                .text(tr(
                    t,
                    "did.output",
                    &translate_params([("chars", format_chars(Some(turn.tool_output)))]),
                ))
                .into(),
        );
    }
    UiElement::new(UiTag::Td)
        .class("turnDid")
        .title(title)
        .children([el(UiTag::Div, &["pills"], pills), mix_bar(&turn.tools)])
        .into()
}

/// Full model answer rendered with the shared compact Markdown primitive.
pub fn answer_body(text_body: &str, _t: &StatsTranslate) -> UiNode {
    UiElement::new(UiTag::Markdown)
        .class("answerBody")
        .text(text_body.to_owned())
        .into()
}

/// One step's detail row: every listed call as an accordion block.
pub fn step_detail_row(
    step: &StatsStepMetrics,
    t: &StatsTranslate,
    state: &StepViewState,
) -> UiNode {
    let calls = &step.calls;
    let total = calls
        .iter()
        .filter_map(|call| finite(call.chars))
        .sum::<f64>();
    let wrap = state.wrap.unwrap_or(false);
    let raw = &state.raw;
    let all_calls = if !step.tools.is_empty() {
        step.tools.iter().map(|item| item.count).sum::<u64>() as usize
    } else {
        calls.len()
    };
    let hidden = all_calls.saturating_sub(calls.len());
    let has_calls = !calls.is_empty() || hidden > 0;
    let mut children = Vec::new();
    if let Some(answer) = &step.answer_body {
        let mut section = vec![
            el(
                UiTag::Div,
                &["detailHead"],
                vec![
                    span(
                        &["detailTitle"],
                        vec![text(tr(t, "detail.answer", &empty_params()))],
                    ),
                    span(
                        &["blockMeta"],
                        vec![text(format!(
                            " · {}",
                            tr(
                                t,
                                "detail.chars",
                                &translate_params([(
                                    "chars",
                                    format_tokens(Some(utf16_len(answer) as f64))
                                )])
                            )
                        ))],
                    ),
                ],
            ),
            answer_body(answer, t),
        ];
        if step.answer_truncated {
            section.push(el(
                UiTag::Div,
                &["blockEmpty"],
                vec![text(tr(t, "detail.answer.truncated", &empty_params()))],
            ));
        }
        children.push(el(UiTag::Section, &["answerSection"], section));
    }
    if has_calls {
        children.push(el(
            UiTag::Div,
            &["detailHead"],
            vec![
                span(
                    &["detailTitle"],
                    vec![text(tr(
                        t,
                        "detail.calls",
                        &translate_params([("count", all_calls.to_string())]),
                    ))],
                ),
                if total > 0.0 {
                    span(
                        &["blockMeta"],
                        vec![text(format!(
                            " · {}",
                            tr(
                                t,
                                "detail.chars",
                                &translate_params([("chars", format_tokens(Some(total)))])
                            )
                        ))],
                    )
                } else {
                    fragment(Vec::new())
                },
                span(
                    &["detailActions"],
                    vec![
                        UiElement::new(UiTag::Button)
                            .class(if wrap { "chipOn" } else { "chip" })
                            .title(tr(t, "detail.wrap.title", &empty_params()))
                            .aria_pressed(wrap)
                            .action(UiAction::StepControl {
                                turn: step.turn,
                                patch: StepViewPatch {
                                    wrap: Some(!wrap),
                                    ..Default::default()
                                },
                            })
                            .text(tr(t, "detail.wrap", &empty_params()))
                            .into(),
                    ],
                ),
            ],
        ));
        children.extend(calls.iter().map(|call| {
            call_block(
                step.turn,
                step.step,
                call,
                t,
                wrap,
                raw.get(&call.call_id).copied().unwrap_or(false),
            )
        }));
        if hidden > 0 {
            children.push(el(
                UiTag::Div,
                &["blockEmpty"],
                vec![text(tr(
                    t,
                    "detail.hidden",
                    &translate_params([
                        ("count", hidden.to_string()),
                        ("limit", CALL_LIMIT.to_string()),
                    ]),
                ))],
            ));
        }
    }
    UiElement::new(UiTag::Tr)
        .key(format!("detail:{}:{}", step.turn, step.step))
        .child(
            UiElement::new(UiTag::Td)
                .class("detailCell")
                .col_span(TOTAL_COLUMNS)
                .children(children)
                .into(),
        )
        .into()
}

/// Step-list controls of a long turn: tool filters and tail/all switching.
pub fn more_rows(
    turn: &StatsTurnMetrics,
    t: &StatsTranslate,
    state: &StepViewState,
) -> Option<UiNode> {
    let total = turn.steps.len();
    let filter = state.filter.clone();
    if total <= STEP_LIMIT && filter.is_none() {
        return None;
    }
    let slice = steps_of(turn, state);
    let mut parts = vec![span(
        &["moreText"],
        vec![text(tr(
            t,
            "steps.total",
            &translate_params([("total", total.to_string())]),
        ))],
    )];
    for item in &turn.tools {
        let selected = filter.as_deref() == Some(item.name.as_str());
        let next_filter = if selected {
            None
        } else {
            Some(item.name.clone())
        };
        parts.push(
            UiElement::new(UiTag::Button)
                .class(if selected { "chipOn" } else { "chip" })
                .title(tr(
                    t,
                    "steps.filter",
                    &translate_params([("tool", item.name.clone())]),
                ))
                .aria_pressed(selected)
                .action(UiAction::StepControl {
                    turn: turn.turn,
                    patch: StepViewPatch {
                        filter: Some(next_filter),
                        ..Default::default()
                    },
                })
                .children([
                    span(&["dot", &tone_class(Some(&item.name))], Vec::new()),
                    text(format!("{} ×{}", item.name, item.count)),
                ])
                .into(),
        );
    }
    if let Some(filter_name) = &filter {
        parts.push(span(
            &["moreText"],
            vec![text(tr(
                t,
                "steps.matched",
                &translate_params([
                    ("count", slice.pool.len().to_string()),
                    ("tool", filter_name.clone()),
                ]),
            ))],
        ));
        parts.push(
            UiElement::new(UiTag::Button)
                .class("button")
                .action(UiAction::StepControl {
                    turn: turn.turn,
                    patch: StepViewPatch {
                        filter: Some(None),
                        ..Default::default()
                    },
                })
                .text(tr(t, "steps.clear", &empty_params()))
                .into(),
        );
    }
    if state.mode == Some(StepListMode::All) && slice.pool.len() > STEP_LIMIT {
        parts.push(
            UiElement::new(UiTag::Button)
                .class("button")
                .action(UiAction::StepControl {
                    turn: turn.turn,
                    patch: StepViewPatch {
                        mode: Some(Some(StepListMode::Tail)),
                        ..Default::default()
                    },
                })
                .text(tr(
                    t,
                    "steps.tail",
                    &translate_params([("limit", STEP_LIMIT.to_string())]),
                ))
                .into(),
        );
    } else if slice.shown.len() < slice.pool.len() {
        parts.push(
            UiElement::new(UiTag::Button)
                .class("button")
                .action(UiAction::StepControl {
                    turn: turn.turn,
                    patch: StepViewPatch {
                        mode: Some(Some(StepListMode::All)),
                        ..Default::default()
                    },
                })
                .text(tr(
                    t,
                    "steps.all",
                    &translate_params([("total", slice.pool.len().to_string())]),
                ))
                .into(),
        );
    }
    Some(
        UiElement::new(UiTag::Tr)
            .key(format!("more:{}", turn.turn))
            .child(
                UiElement::new(UiTag::Td)
                    .class("moreCell")
                    .col_span(TOTAL_COLUMNS)
                    .children(parts)
                    .into(),
            )
            .into(),
    )
}

/// One synthetic non-step event row.
pub fn event_row(event: &StatsEventMetrics, t: &StatsTranslate) -> UiNode {
    let metrics = MetricsValues::default();
    let detail = event_detail(event, t);
    let side = event_side_label(event, t);
    let base_title = tr(t, "event.title", &empty_params());
    let title = event
        .error
        .as_ref()
        .map_or(base_title.clone(), |error| format!("{base_title}\n{error}"));
    UiElement::new(UiTag::Tr)
        .class("eventRow")
        .title(title.clone())
        .children([
            UiElement::new(UiTag::Td)
                .class("stepCell")
                .child(span(
                    &["rowTagWhen"],
                    vec![
                        span(&["compactionTag"], vec![text(event_label(event.kind, t))]),
                        span(&["stepClock"], vec![text(format_clock(Some(event.time)))]),
                    ],
                ))
                .into(),
            UiElement::new(UiTag::Td)
                .class("promptCell")
                .child(span(&["stepWhen"], vec![text(side)]))
                .into(),
            el(UiTag::Td, &["stepDid"], vec![text(detail)]),
            context_cell(None, Some("stepMetric"), None),
            metric_cells_node(&metrics_cells(&metrics, t), Some("stepMetric")),
            UiElement::new(UiTag::Td)
                .class("stepMetric")
                .title(title)
                .text(DASH)
                .into(),
        ])
        .into()
}

/// One synthetic compaction row shown between the steps it ran between.
pub fn compaction_row(
    compaction: &StatsCompactionMetrics,
    t: &StatsTranslate,
    now: f64,
    scale: f64,
) -> UiNode {
    let metrics = MetricsValues {
        context: compaction.context,
        output: compaction.output,
        cache_hit: compaction.cache_hit,
        ttft: None,
        model: None,
        tps: None,
        tool: None,
        cache_read: compaction.cache_read,
        cache_write: compaction.cache_write,
        cache_context: compaction.context,
        ..Default::default()
    };
    let cells = metrics_cells(&metrics, t);
    let value = TimeState {
        running: compaction.running,
        start_time: Some(compaction.start_time),
        wall: compaction.wall,
        ttft: None,
        model: None,
        tool: None,
        tool_wall: None,
    };
    let range = format!(
        "{}{}",
        format_clock(Some(compaction.start_time)),
        compaction
            .end_time
            .map_or(String::new(), |end| format!("–{}", format_clock(Some(end))))
    );
    let mut parts = Vec::new();
    if let Some(tokens) = finite(compaction.shadowed_tokens) {
        parts.push(tr(
            t,
            "compaction.shadowed",
            &translate_params([("tokens", format_tokens(Some(tokens)))]),
        ));
    }
    if let Some(chars) = finite(compaction.summary_chars) {
        parts.push(tr(
            t,
            "compaction.summary",
            &translate_params([("chars", format_chars(Some(chars)))]),
        ));
    }
    if parts.is_empty() {
        parts.push(tr(t, "compaction.running", &empty_params()));
    }
    let model = if compaction.provider.is_some() && compaction.model.is_some() {
        format!(
            "{} / {}",
            compaction.provider.as_deref().unwrap_or(""),
            compaction.model.as_deref().unwrap_or("")
        )
    } else {
        tr(t, "compaction.running", &empty_params())
    };
    UiElement::new(UiTag::Tr)
        .class("compactionRow")
        .title(tr(t, "compaction.title", &empty_params()))
        .children([
            UiElement::new(UiTag::Td)
                .class("stepCell")
                .child(span(
                    &["rowTagWhen"],
                    vec![
                        span(
                            &["compactionTag"],
                            vec![text(tr(t, "compaction.label", &empty_params()))],
                        ),
                        span(&["stepClock"], vec![text(range)]),
                    ],
                ))
                .into(),
            UiElement::new(UiTag::Td)
                .classes(["promptCell", "stepWhen"])
                .title(model.clone())
                .text(model)
                .into(),
            el(UiTag::Td, &["stepDid"], vec![text(parts.join(" · "))]),
            context_cell(compaction.context, Some("stepMetric"), None),
            metric_cells_node(&cells, Some("stepMetric")),
            time_cell(
                &value,
                scale.max(compaction.wall.unwrap_or(0.0)),
                None,
                Some("stepMetric"),
                Some("barStep"),
                now,
                t,
            ),
        ])
        .into()
}

/// Row state of one turn's step rows (no turn header fields).
pub struct StepRowsOptions<'a> {
    pub turn: &'a StatsTurnMetrics,
    pub t: &'a StatsTranslate,
    pub now: f64,
    pub state: &'a StepViewState,
    pub show_events: bool,
    pub show_context_delta: bool,
}

/// Rendered rows of one turn: step-list controls and step rows.
pub fn step_rows(options: &StepRowsOptions<'_>) -> Vec<UiNode> {
    let turn = options.turn;
    let t = options.t;
    let gaps = step_gaps(turn);
    let deltas = options.show_context_delta.then(|| context_deltas(turn));
    let step_scale = turn.steps.iter().fold(0.0, |max, step| {
        super::logic::total_span(&TimeState::from(step), options.now)
            .filter(|span| *span > max)
            .unwrap_or(max)
    });
    let slice = steps_of(turn, options.state);
    let compactions: &[StatsCompactionMetrics] = if options.show_events {
        &turn.compactions
    } else {
        &[]
    };
    let events: &[StatsEventMetrics] = if options.show_events {
        &turn.events
    } else {
        &[]
    };
    let mut next_compaction = 0usize;
    let mut next_event = 0usize;
    let mut rows = Vec::new();

    for step in &slice.shown {
        let boundary = step.start_time.unwrap_or(f64::INFINITY);
        while next_compaction < compactions.len()
            && compactions[next_compaction].start_time <= boundary
        {
            rows.push(compaction_row(
                &compactions[next_compaction],
                t,
                options.now,
                step_scale,
            ));
            next_compaction += 1;
        }
        while next_event < events.len() && events[next_event].time <= boundary {
            rows.push(event_row(&events[next_event], t));
            next_event += 1;
        }

        let cells = metrics_cells(&MetricsValues::from(*step), t);
        let gap = gaps.get(&step.step).copied();
        let visible_gap = gap.filter(|gap| *gap >= STEP_GAP_MIN_MS);
        let expanded = options.state.open.get(&step.step).copied().unwrap_or(false);
        let has_answer = step.answer_body.is_some();
        let has_detail = !step.calls.is_empty() || has_answer;
        let mut row = UiElement::new(UiTag::Tr)
            .key(format!("step:{}:{}", turn.turn, step.step))
            .data("turn", turn.turn.to_string());
        if has_detail {
            row = row
                .class("stepRowClickable")
                .title(tr(t, "detail.title", &empty_params()))
                .action(UiAction::ToggleStepDetail {
                    turn: turn.turn,
                    step: step.step,
                });
        }
        if step.tool_errors > 0 {
            row = row.class("stepRowError");
        }

        let mut scope_children = Vec::new();
        if has_detail {
            scope_children.push(
                UiElement::new(UiTag::Button)
                    .class("rowToggle")
                    .aria_expanded(expanded)
                    .aria_label(tr(
                        t,
                        "step.toggle.aria",
                        &translate_params([("step", step.step.to_string())]),
                    ))
                    .title(tr(t, "detail.title", &empty_params()))
                    .action(UiAction::ToggleStepDetail {
                        turn: turn.turn,
                        step: step.step,
                    })
                    .stop_propagation()
                    .text(tr(
                        t,
                        "step.label",
                        &translate_params([("step", step.step.to_string())]),
                    ))
                    .into(),
            );
        } else {
            scope_children.push(text(tr(
                t,
                "step.label",
                &translate_params([("step", step.step.to_string())]),
            )));
        }
        scope_children.push(scope_markers(super::model::ScopeState::from(*step), t));
        if finite(step.start_time).is_none() {
            scope_children.push(
                UiElement::new(UiTag::Span)
                    .class("partialHint")
                    .title(tr(t, "step.partial.title", &empty_params()))
                    .text(format!(" · {}", tr(t, "step.partial", &empty_params())))
                    .into(),
            );
        }
        if has_detail {
            scope_children.push(span(
                &["detailHint"],
                vec![text(format!(
                    " · {}",
                    tr(
                        t,
                        if expanded {
                            "detail.hide"
                        } else {
                            "detail.show"
                        },
                        &empty_params()
                    )
                ))],
            ));
        }

        let started_title = finite(step.start_time).map(|start| {
            let mut title = vec![tr(
                t,
                "step.started.title",
                &translate_params([("time", format_date_time_ms(Some(start)))]),
            )];
            if let Some(gap) = visible_gap {
                title.push(tr(
                    t,
                    "bar.gap",
                    &translate_params([("value", format_ms(Some(gap)))]),
                ));
            }
            title.join("\n")
        });
        let mut when_children = Vec::new();
        if let Some(start) = finite(step.start_time) {
            when_children.push(span(
                &["stepClock"],
                vec![text(format_step_clock(Some(start)))],
            ));
            if let Some(gap) = visible_gap {
                when_children.push(span(
                    &["stepGap"],
                    vec![text(tr(
                        t,
                        "bar.gap",
                        &translate_params([("value", format_ms(Some(gap)))]),
                    ))],
                ));
            }
        }

        row = row.children([
            el(UiTag::Td, &["stepCell"], scope_children),
            UiElement::new(UiTag::Td)
                .class("promptCell")
                .maybe_title(started_title)
                .child(span(&["stepWhen"], when_children))
                .into(),
            step_did_cell(step, t),
            context_cell(
                step.context,
                Some("stepMetric"),
                deltas
                    .as_ref()
                    .and_then(|deltas| deltas.get(&step.step))
                    .copied(),
            ),
            metric_cells_node(&cells, Some("stepMetric")),
            time_cell(
                &TimeState::from(*step),
                step_scale,
                gap,
                Some("stepMetric"),
                Some("barStep"),
                options.now,
                t,
            ),
        ]);
        rows.push(row.into());
        if expanded {
            rows.push(step_detail_row(step, t, options.state));
        }
    }

    while next_compaction < compactions.len() {
        rows.push(compaction_row(
            &compactions[next_compaction],
            t,
            options.now,
            step_scale,
        ));
        next_compaction += 1;
    }
    while next_event < events.len() {
        rows.push(event_row(&events[next_event], t));
        next_event += 1;
    }
    rows
}

/// Table state shared by one turn's rendered rows.
pub struct TurnRowsOptions<'a> {
    pub turn: &'a StatsTurnMetrics,
    pub t: &'a StatsTranslate,
    pub now: f64,
    pub open: bool,
    pub state: &'a StepViewState,
    pub turn_scale: f64,
    pub context_mode: super::model::ContextMode,
    pub show_events: bool,
    pub show_context_delta: bool,
    pub context_delta: Option<f64>,
}

/// All rows of one turn: the clickable header, then the expanded body.
pub fn turn_rows(options: &TurnRowsOptions<'_>) -> Vec<UiNode> {
    let turn = options.turn;
    let t = options.t;
    let cells = metrics_cells(&MetricsValues::from(turn), t);
    let mut rows = Vec::new();
    let mut scope_children = vec![
        UiElement::new(UiTag::Button)
            .class("rowToggle")
            .aria_expanded(options.open)
            .aria_label(tr(
                t,
                "turn.toggle.aria",
                &translate_params([("turn", turn.turn.to_string())]),
            ))
            .title(tr(t, "turn.toggle.title", &empty_params()))
            .action(UiAction::ToggleTurn { turn: turn.turn })
            .stop_propagation()
            .text(tr(
                t,
                "turn.label",
                &translate_params([("turn", turn.turn.to_string())]),
            ))
            .into(),
    ];
    if let Some(start) = finite(turn.start_time) {
        scope_children.push(
            UiElement::new(UiTag::Span)
                .class("turnClock")
                .title(tr(
                    t,
                    "turn.started",
                    &translate_params([("time", format_date_time(Some(start)))]),
                ))
                .text(format!(" · {}", format_date_time_short(Some(start))))
                .into(),
        );
    }
    scope_children.push(scope_markers(super::model::ScopeState::from(turn), t));
    rows.push(
        UiElement::new(UiTag::Tr)
            .key(format!("turn:{}", turn.turn))
            .data("turn", turn.turn.to_string())
            .class("turnRow")
            .action(UiAction::ToggleTurn { turn: turn.turn })
            .title(tr(t, "turn.toggle.title", &empty_params()))
            .children([
                el(UiTag::Td, &["turnCell"], scope_children),
                prompt_cell(turn, t, Some("promptCellTurn")),
                turn_did_cell(turn, t),
                context_cell(
                    turn_context(turn, options.context_mode),
                    Some("turnMetric"),
                    options.context_delta,
                ),
                metric_cells_node(&cells, Some("turnMetric")),
                time_cell(
                    &TimeState::from(turn),
                    options.turn_scale,
                    None,
                    Some("turnMetric"),
                    Some("barTurn"),
                    options.now,
                    t,
                ),
            ])
            .into(),
    );
    if !options.open {
        return rows;
    }
    if let Some(controls) = more_rows(turn, t, options.state) {
        rows.push(controls);
    }
    rows.extend(step_rows(&StepRowsOptions {
        turn,
        t,
        now: options.now,
        state: options.state,
        show_events: options.show_events,
        show_context_delta: options.show_context_delta,
    }));
    rows
}

/// Footer button that switches between enabled and disabled styling.
pub fn table_button(caption: &str, enabled: bool) -> UiNode {
    let mut button = UiElement::new(UiTag::Button)
        .class(if enabled { "button" } else { "buttonOff" })
        .disabled(!enabled)
        .text(caption.to_owned());
    if enabled {
        button = button.action(UiAction::Activate);
    }
    button.into()
}

#[cfg(test)]
mod tests {
    use super::super::tree::elements_of;
    use super::*;
    use std::sync::Arc;

    fn translator() -> StatsTranslate {
        Arc::new(|key, params| {
            let mut out = key.to_owned();
            for (name, value) in params {
                out.push_str(&format!(" {name}={value}"));
            }
            out
        })
    }

    #[test]
    fn long_turn_receives_filter_and_show_all_controls() {
        let t = translator();
        let mut turn = StatsTurnMetrics::default();
        turn.turn = 1;
        for step in 1..=30u64 {
            turn.steps.push(StatsStepMetrics {
                turn: 1,
                step,
                tools: vec![StatsToolCount {
                    name: "read".into(),
                    count: 1,
                }],
                ..Default::default()
            });
        }
        turn.tools.push(StatsToolCount {
            name: "read".into(),
            count: 30,
        });
        let state = StepViewState::default();
        let controls = more_rows(&turn, &t, &state).expect("long turn controls");
        let plain = controls.plain_text();
        assert!(plain.contains("steps.total"));
        assert!(plain.contains("steps.all"));
        let elements = elements_of(&controls);
        assert!(
            elements
                .iter()
                .any(|element| element.classes.iter().any(|class| class == "chip"))
        );
    }

    #[test]
    fn turn_rows_contain_header_and_detail_action() {
        let t = translator();
        let mut turn = StatsTurnMetrics::default();
        turn.turn = 2;
        turn.steps.push(StatsStepMetrics {
            turn: 2,
            step: 1,
            calls: vec![StatsCall {
                call_id: "c".into(),
                name: Some("read".into()),
                text: Some("body".into()),
                ..Default::default()
            }],
            answer_body: Some("answer".into()),
            ..Default::default()
        });
        let mut state = StepViewState::default();
        state.open.insert(1, true);
        let rows = turn_rows(&TurnRowsOptions {
            turn: &turn,
            t: &t,
            now: 0.0,
            open: true,
            state: &state,
            turn_scale: 0.0,
            context_mode: super::super::model::ContextMode::Latest,
            show_events: true,
            show_context_delta: true,
            context_delta: None,
        });
        assert!(rows.len() >= 2);
        assert!(
            rows.iter()
                .any(|row| row.plain_text().contains("detail.answer"))
        );
    }
}
