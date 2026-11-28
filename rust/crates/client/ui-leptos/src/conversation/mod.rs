//! Streaming transcript rendering.

use std::cell::Cell;
use std::rc::Rc;

use dsh_client_ui_core::conversation::{
    TranscriptRow, TranscriptRowContent, TranscriptRowDetail, TranscriptRowKind,
};
use dsh_client_ui_core::locale::{MessageCatalog, PresentationCopy};
use dsh_client_ui_core::conversation::{TranscriptRow, TranscriptRowKind};
use dsh_client_ui_core::locale::{BrowserChromeCopy, interpolate};
use leptos::prelude::*;

use crate::platform::{localized_copy, use_message_catalog};

#[derive(Clone, Debug, PartialEq, Eq)]
enum MarkdownBlock {
    Heading(u8, String),
    Code(String),
    List(Vec<String>),
    Paragraph(String),
}

/// Small safe Markdown subset rendered as DOM text nodes. Raw HTML is text,
/// never markup; unsupported inline constructs keep their source spelling.
fn parse_markdown(text: &str) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let mut code: Option<String> = None;
    let mut list: Vec<String> = Vec::new();
    let flush_paragraph = |paragraph: &mut String, blocks: &mut Vec<MarkdownBlock>| {
        if !paragraph.trim().is_empty() {
            blocks.push(MarkdownBlock::Paragraph(paragraph.trim().to_owned()));
            paragraph.clear();
        }
    };
    let flush_list = |list: &mut Vec<String>, blocks: &mut Vec<MarkdownBlock>| {
        if !list.is_empty() {
            blocks.push(MarkdownBlock::List(std::mem::take(list)));
        }
    };
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            flush_paragraph(&mut paragraph, &mut blocks);
            flush_list(&mut list, &mut blocks);
            if let Some(body) = code.take() {
                blocks.push(MarkdownBlock::Code(body));
            } else {
                code = Some(String::new());
            }
            continue;
        }
        if let Some(body) = &mut code {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(line);
            continue;
        }
        if let Some(level) = line
            .chars()
            .take_while(|ch| *ch == '#')
            .count()
            .checked_sub(0)
            && (1..=6).contains(&level)
            && line.chars().nth(level) == Some(' ')
        {
            flush_paragraph(&mut paragraph, &mut blocks);
            flush_list(&mut list, &mut blocks);
            blocks.push(MarkdownBlock::Heading(
                level as u8,
                line[level + 1..].trim().to_owned(),
            ));
            continue;
        }
        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            flush_paragraph(&mut paragraph, &mut blocks);
            list.push(item.trim().to_owned());
            continue;
        }
        flush_list(&mut list, &mut blocks);
        if line.trim().is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
        } else {
            if !paragraph.is_empty() {
                paragraph.push('\n');
            }
            paragraph.push_str(line);
        }
    }
    if let Some(body) = code.take() {
        blocks.push(MarkdownBlock::Code(body));
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    flush_list(&mut list, &mut blocks);
    blocks
}

fn render_block(block: MarkdownBlock) -> AnyView {
    match block {
        MarkdownBlock::Heading(1, text) => view! { <h1>{text}</h1> }.into_any(),
        MarkdownBlock::Heading(2, text) => view! { <h2>{text}</h2> }.into_any(),
        MarkdownBlock::Heading(_, text) => view! { <h3>{text}</h3> }.into_any(),
        MarkdownBlock::Code(text) => {
            view! { <pre class="dsh-md-code"><code>{text}</code></pre> }.into_any()
        }
        MarkdownBlock::List(items) => view! {
            <ul>
                {items.into_iter().map(|item| view! { <li>{item}</li> }.into_any()).collect_view()}
            </ul>
        }
        .into_any(),
        MarkdownBlock::Paragraph(text) => view! { <p>{text}</p> }.into_any(),
    }
}

#[component]
fn MarkdownText(#[prop(into)] text: Signal<String>) -> impl IntoView {
    view! {
        <div class="dsh-markdown">
            {move || {
                let blocks = parse_markdown(&text.get());
                blocks.into_iter().map(render_block).collect_view()
            }}
        </div>
    }
}

fn localized_content(content: &TranscriptRowContent, catalog: &MessageCatalog) -> String {
    match content {
        TranscriptRowContent::Raw(text) => text.clone(),
        TranscriptRowContent::UserMessage { text, attachments } => {
            let mut out = text.clone();
            if *attachments > 0 {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                let count = attachments.to_string();
                out.push_str(
                    &PresentationCopy::TranscriptAttachments
                        .resolve_with(catalog, &[("count", count.as_str())]),
                );
            }
            out
        }
        TranscriptRowContent::ToolRunning { name } => PresentationCopy::TranscriptToolRunning
            .resolve_with(catalog, &[("name", name.as_str())]),
        TranscriptRowContent::ToolResult { text } => text
            .clone()
            .unwrap_or_else(|| PresentationCopy::TranscriptToolCompleted.resolve(catalog)),
        TranscriptRowContent::ToolLifecycle { event } => PresentationCopy::TranscriptToolLifecycle
            .resolve_with(catalog, &[("event", event.as_str())]),
        TranscriptRowContent::TurnStarted => {
            PresentationCopy::TranscriptTurnStarted.resolve(catalog)
        }
        TranscriptRowContent::TurnFinished => {
            PresentationCopy::TranscriptTurnFinished.resolve(catalog)
        }
        TranscriptRowContent::CommandRunning { name } => PresentationCopy::TranscriptCommandRunning
            .resolve_with(catalog, &[("name", name.as_str())]),
        TranscriptRowContent::CommandFinished { text } => text
            .clone()
            .unwrap_or_else(|| PresentationCopy::TranscriptCommandFinished.resolve(catalog)),
        TranscriptRowContent::AgentError { message } => message
            .clone()
            .unwrap_or_else(|| PresentationCopy::TranscriptAgentError.resolve(catalog)),
        TranscriptRowContent::ToolCalling { name } => PresentationCopy::TranscriptToolCalling
            .resolve_with(catalog, &[("name", name.as_str())]),
        TranscriptRowContent::Group(entries) => entries
            .iter()
            .map(|entry| localized_content(entry, catalog))
            .filter(|entry| !entry.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn row_class(kind: &TranscriptRowKind) -> &'static str {
    match kind {
        TranscriptRowKind::User => "dsh-row dsh-row-user",
        TranscriptRowKind::Assistant => "dsh-row dsh-row-assistant",
        TranscriptRowKind::Reasoning => "dsh-row dsh-row-reasoning",
        TranscriptRowKind::Process => "dsh-row dsh-row-process",
        TranscriptRowKind::Notice => "dsh-row dsh-row-notice",
        TranscriptRowKind::Error => "dsh-row dsh-row-error",
    }
}

fn row_copy(kind: &TranscriptRowKind) -> PresentationCopy {
    match kind {
        TranscriptRowKind::User => PresentationCopy::TranscriptRoleUser,
        TranscriptRowKind::Assistant => PresentationCopy::TranscriptRoleAssistant,
        TranscriptRowKind::Reasoning => PresentationCopy::TranscriptRoleReasoning,
        TranscriptRowKind::Process => PresentationCopy::TranscriptRoleProcess,
        TranscriptRowKind::Notice => PresentationCopy::TranscriptRoleNotice,
        TranscriptRowKind::Error => PresentationCopy::TranscriptRoleError,
fn row_label(kind: &TranscriptRowKind, copy: &BrowserChromeCopy) -> String {
    match kind {
        TranscriptRowKind::User => copy.role_user.clone(),
        TranscriptRowKind::Assistant => copy.role_assistant.clone(),
        TranscriptRowKind::Reasoning => copy.role_reasoning.clone(),
        TranscriptRowKind::Process => copy.role_process.clone(),
        TranscriptRowKind::Notice => copy.role_notice.clone(),
        TranscriptRowKind::Error => copy.role_error.clone(),
    }
}

#[component]
fn TranscriptRowView(
    row: TranscriptRow,
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
) -> impl IntoView {
    let class = row_class(&row.kind);
    let kind = row.kind.clone();
    let detail = row.detail.clone();
    let has_detail = detail.is_some();
    let catalog = use_message_catalog();
    let row_label = localized_copy(catalog, row_copy(&row.kind));
    let content = row.content.clone();
    let content_catalog = catalog;
    let text = Signal::derive(move || {
        content_catalog.with(|catalog| localized_content(&content, catalog))
    });
    let detail_text = move || {
        catalog.with(|catalog| match detail.as_ref() {
            Some(TranscriptRowDetail::Streaming) => {
                PresentationCopy::TranscriptRunning.resolve(catalog)
            }
            Some(TranscriptRowDetail::ProcessSteps(count)) => {
                let copy = if *count == 1 {
                    PresentationCopy::ProcessStepCountOne
                } else {
                    PresentationCopy::ProcessStepCountOther
                };
                let count = count.to_string();
                copy.resolve_with(catalog, &[("count", count.as_str())])
            }
            None => String::new(),
        })
    };
    view! {
        <article class=class data-key=row.key.clone() aria-label=row_label>
            {has_detail.then(move || view! {
                <header><span class="dsh-row-detail">{detail_text}</span></header>
            })}
            <MarkdownText text=text/>
        <article class=class data-key=row.key.clone()>
            <header>
                <strong>{move || copy.with(|copy| row_label(&kind, copy))}</strong>
                {detail.map(|detail| view! { <span class="dsh-row-detail">{detail}</span> }.into_any())}
            </header>
            <MarkdownText text=row.text/>
        </article>
    }
}

/// Incremental transcript with bounded rendering and bottom-follow restoration.
/// Row identity comes from neutral keys. Long reconnect baselines render their
/// tail first; older rows page in without growing the DOM to the full history.
#[component]
pub fn ConversationTranscript(
    rows: ReadSignal<Vec<TranscriptRow>>,
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
) -> impl IntoView {
    const INITIAL_ROWS: usize = 200;
    const PAGE_ROWS: usize = 200;
    const FOLLOW_BOTTOM_PX: i32 = 64;

    let scroll_ref = NodeRef::<leptos::html::Div>::new();
    let follow_bottom = Rc::new(Cell::new(true));
    let older_pages = RwSignal::new(0usize);

    let effect_follow = follow_bottom.clone();
    Effect::new(move |_| {
        let count = rows.with(Vec::len);
        if count > 0
            && effect_follow.get()
            && let Some(element) = scroll_ref.get()
        {
            element.set_scroll_top(element.scroll_height());
        }
    });

    let scroll_follow = follow_bottom.clone();
    let visible_rows = move || {
        let all = rows.get();
        let budget = INITIAL_ROWS + older_pages.get() * PAGE_ROWS;
        let start = all.len().saturating_sub(budget);
        all[start..].to_vec()
    };
    let hidden_count = move || {
        let len = rows.with(Vec::len);
        let budget = INITIAL_ROWS + older_pages.get() * PAGE_ROWS;
        len.saturating_sub(budget)
    };
    let has_hidden_rows = move || hidden_count() > 0;
    let catalog = use_message_catalog();
    let transcript_label = localized_copy(catalog, PresentationCopy::ChatView);
    let load_older_text = localized_copy(catalog, PresentationCopy::ChatLoadOlder);
    let empty_text = localized_copy(catalog, PresentationCopy::ComposerPlaceholder);

    view! {
        <div
            class="dsh-transcript"
            aria-label=transcript_label
            aria-label=move || copy.with(|copy| copy.transcript_label.clone())
            node_ref=scroll_ref
            on:scroll=move |event| {
                let element = event_target::<web_sys::HtmlDivElement>(&event);
                let distance = element.scroll_height() - element.scroll_top() - element.client_height();
                scroll_follow.set(distance <= FOLLOW_BOTTOM_PX);
            }
        >
            <Show when=has_hidden_rows>
                <div class="dsh-transcript-window-control">
                    <button type="button" on:click=move |_| older_pages.update(|pages| *pages += 1)>
                        {load_older_text}
                        {move || copy.with(|copy| interpolate(&copy.show_earlier, &[("count", hidden_count().min(PAGE_ROWS).to_string().as_str())]))}
                    </button>
                </div>
            </Show>
            <Show
                when=move || !rows.with(Vec::is_empty)
                fallback=move || view! { <div class="dsh-empty-transcript">{empty_text.clone()}</div> }
                fallback=move || view! { <div class="dsh-empty-transcript">{move || copy.with(|copy| copy.empty_transcript.clone())}</div> }
            >
                <For
                    each=visible_rows
                    key=|row| row.key.clone()
                    children=move |row| view! { <TranscriptRowView row=row copy=copy/> }
                />
            </Show>
        </div>
    }
}
