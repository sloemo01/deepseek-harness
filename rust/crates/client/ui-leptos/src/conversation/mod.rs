//! Streaming transcript rendering.

use dsh_client_ui_core::conversation::{TranscriptRow, TranscriptRowKind};
use leptos::prelude::*;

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
fn MarkdownText(text: String) -> impl IntoView {
    let blocks = parse_markdown(&text);
    view! { <div class="dsh-markdown">{blocks.into_iter().map(render_block).collect_view()}</div> }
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

fn row_label(kind: &TranscriptRowKind) -> &'static str {
    match kind {
        TranscriptRowKind::User => "You",
        TranscriptRowKind::Assistant => "Assistant",
        TranscriptRowKind::Reasoning => "Reasoning",
        TranscriptRowKind::Process => "Process",
        TranscriptRowKind::Notice => "Notice",
        TranscriptRowKind::Error => "Error",
    }
}

#[component]
fn TranscriptRowView(row: TranscriptRow) -> impl IntoView {
    let class = row_class(&row.kind);
    let label = row_label(&row.kind);
    let detail = row.detail.clone();
    view! {
        <article class=class data-key=row.key.clone()>
            <header>
                <strong>{label}</strong>
                {detail.map(|detail| view! { <span class="dsh-row-detail">{detail}</span> }.into_any())}
            </header>
            <MarkdownText text=row.text/>
        </article>
    }
}

/// Incremental transcript with bottom-follow restoration. The adapter keeps
/// the DOM as the only rendered copy; row identity comes from neutral keys.
#[component]
pub fn ConversationTranscript(rows: ReadSignal<Vec<TranscriptRow>>) -> impl IntoView {
    let scroll_ref = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        let count = rows.with(Vec::len);
        if count > 0
            && let Some(element) = scroll_ref.get()
        {
            element.set_scroll_top(element.scroll_height());
        }
    });
    view! {
        <div class="dsh-transcript" aria-label="Conversation transcript" node_ref=scroll_ref>
            <Show
                when=move || !rows.with(Vec::is_empty)
                fallback=|| view! { <div class="dsh-empty-transcript">"Start a conversation below."</div> }
            >
                <For
                    each=move || rows.get()
                    key=|row| row.key.clone()
                    children=|row| view! { <TranscriptRowView row=row/> }
                />
            </Show>
        </div>
    }
}
