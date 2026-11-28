//! Markdown DOM adapter over the neutral parsed node tree.
//!
//! This renderer never uses `inner_html`/HTML interpolation. Raw HTML was
//! already dropped by the neutral parser; every text node is inserted as text.

use dsh_client_ui_core::markdown::{MarkdownBlock, MarkdownInline, TableAlignment, parse_markdown};
use leptos::prelude::*;

/// Markdown document rendered from source text.
#[component]
pub fn Markdown(
    #[prop(into)] source: TextProp,
    #[prop(optional)] streaming: bool,
) -> impl IntoView {
    view! {
        <div class="dsh-markdown" data-streaming=streaming.then_some("")>
            {move || render_blocks(&parse_markdown(source.get().as_ref()))}
        </div>
    }
}

/// Render an already parsed neutral tree.
#[component]
pub fn MarkdownBlocks(blocks: Vec<MarkdownBlock>) -> impl IntoView {
    view! { <div class="dsh-markdown">{render_blocks(&blocks)}</div> }
}

fn render_blocks(blocks: &[MarkdownBlock]) -> Vec<AnyView> {
    blocks.iter().cloned().map(render_block).collect()
}

fn render_inlines(inlines: &[MarkdownInline]) -> Vec<AnyView> {
    inlines.iter().cloned().map(render_inline).collect()
}

fn render_block(block: MarkdownBlock) -> AnyView {
    match block {
        MarkdownBlock::Paragraph(children) => {
            view! { <p>{render_inlines(&children)}</p> }.into_any()
        }
        MarkdownBlock::Heading { depth, children } => match depth {
            1 => view! { <h1>{render_inlines(&children)}</h1> }.into_any(),
            2 => view! { <h2>{render_inlines(&children)}</h2> }.into_any(),
            3 => view! { <h3>{render_inlines(&children)}</h3> }.into_any(),
            4 => view! { <h4>{render_inlines(&children)}</h4> }.into_any(),
            5 => view! { <h5>{render_inlines(&children)}</h5> }.into_any(),
            _ => view! { <h6>{render_inlines(&children)}</h6> }.into_any(),
        },
        MarkdownBlock::BlockQuote(children) => {
            view! { <blockquote>{render_blocks(&children)}</blockquote> }.into_any()
        }
        MarkdownBlock::CodeBlock { language, code, .. } => {
            let class = language.map(|language| format!("language-{language}"));
            view! {
                <pre><code class=class>{code}</code></pre>
            }
            .into_any()
        }
        MarkdownBlock::List {
            ordered,
            start,
            items,
        } => {
            let items = items
                .into_iter()
                .map(|item| view! { <li>{render_blocks(&item)}</li> }.into_any())
                .collect::<Vec<_>>();
            if ordered {
                view! { <ol start=start.filter(|start| *start != 1).map(|start| start.to_string())>{items}</ol> }.into_any()
            } else {
                view! { <ul>{items}</ul> }.into_any()
            }
        }
        MarkdownBlock::Table {
            alignments,
            header,
            rows,
        } => {
            let alignment = |index: usize| {
                alignments
                    .get(index)
                    .copied()
                    .unwrap_or(TableAlignment::None)
            };
            let header = header
                .into_iter()
                .enumerate()
                .map(|(index, cell)| {
                    view! { <th data-align=alignment_name(alignment(index))>{render_inlines(&cell)}</th> }.into_any()
                })
                .collect::<Vec<_>>();
            let rows = rows
                .into_iter()
                .map(|row| {
                    let cells = row
                        .into_iter()
                        .enumerate()
                        .map(|(index, cell)| {
                            view! { <td data-align=alignment_name(alignment(index))>{render_inlines(&cell)}</td> }
                                .into_any()
                        })
                        .collect::<Vec<_>>();
                    view! { <tr>{cells}</tr> }.into_any()
                })
                .collect::<Vec<_>>();
            view! {
                <table>
                    <thead><tr>{header}</tr></thead>
                    <tbody>{rows}</tbody>
                </table>
            }
            .into_any()
        }
        MarkdownBlock::FootnoteDefinition { label, children } => view! {
            <section class="dsh-footnote" data-footnote=label.clone()>
                <span class="dsh-footnote-label">{label.clone()}</span>
                {render_blocks(&children)}
            </section>
        }
        .into_any(),
        MarkdownBlock::ThematicBreak => view! { <hr /> }.into_any(),
    }
}

fn alignment_name(alignment: TableAlignment) -> &'static str {
    match alignment {
        TableAlignment::None => "none",
        TableAlignment::Left => "left",
        TableAlignment::Center => "center",
        TableAlignment::Right => "right",
    }
}

fn render_inline(inline: MarkdownInline) -> AnyView {
    match inline {
        MarkdownInline::Text(text) => text.into_any(),
        MarkdownInline::Code(code) => view! { <code>{code}</code> }.into_any(),
        MarkdownInline::Strong(children) => {
            view! { <strong>{render_inlines(&children)}</strong> }.into_any()
        }
        MarkdownInline::Emphasis(children) => {
            view! { <em>{render_inlines(&children)}</em> }.into_any()
        }
        MarkdownInline::Delete(children) => {
            view! { <del>{render_inlines(&children)}</del> }.into_any()
        }
        MarkdownInline::Superscript(children) => {
            view! { <sup>{render_inlines(&children)}</sup> }.into_any()
        }
        MarkdownInline::Subscript(children) => {
            view! { <sub>{render_inlines(&children)}</sub> }.into_any()
        }
        MarkdownInline::Link {
            href,
            title,
            children,
        } => {
            let safe = safe_href(&href);
            if let Some(href) = safe {
                view! {
                    <a href=href title=title target="_blank" rel="noreferrer noopener">
                        {render_inlines(&children)}
                    </a>
                }
                .into_any()
            } else {
                view! { <span data-inert-link>{render_inlines(&children)}</span> }.into_any()
            }
        }
        MarkdownInline::Image { src, title, alt } => {
            if let Some(src) = safe_image_src(&src) {
                view! { <img src=src alt=alt title=title loading="lazy" /> }.into_any()
            } else {
                view! { <span data-inert-image>{alt}</span> }.into_any()
            }
        }
        MarkdownInline::FootnoteReference(label) => {
            view! { <sup data-footnote-reference=label.clone()>{format!("[{label}]")}</sup> }
                .into_any()
        }
        MarkdownInline::SoftBreak => "\n".into_any(),
        MarkdownInline::HardBreak => view! { <br /> }.into_any(),
    }
}

fn split_scheme(url: &str) -> Option<String> {
    let url = url.trim();
    let end = url
        .find([':', '/', '?', '#'])
        .filter(|_| url.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))?;
    let (scheme, _) = url.split_at(end);
    if !scheme.ends_with(':')
        && scheme
            .chars()
            .skip(1)
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && url.as_bytes().get(end) == Some(&b':')
    {
        Some(scheme.to_ascii_lowercase())
    } else {
        None
    }
}

/// Safe external-link destination policy mirrored from the oracle: absolute
/// URLs only, with executable and embedded-document protocols rejected.
pub fn safe_href(url: &str) -> Option<String> {
    let url = url.trim();
    if url.chars().any(char::is_control) {
        return None;
    }
    let scheme = split_scheme(url)?;
    if matches!(scheme.as_str(), "javascript" | "vbscript" | "data" | "blob") {
        None
    } else {
        Some(url.to_owned())
    }
}

/// Remote images are limited to absolute HTTP(S), matching the oracle's
/// unrewritten image behavior. Owner-mediated local image rewriting belongs to
/// a later conversation lane contract.
pub fn safe_image_src(url: &str) -> Option<String> {
    let url = url.trim();
    let scheme = split_scheme(url)?;
    matches!(scheme.as_str(), "http" | "https").then(|| url.to_owned())
}
