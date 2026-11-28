//! Browser composer, attachment chips, picker, paste, and drag-drop surface.

use dsh_client_ui_core::composer::{
    AttachmentUploadState, ComposerAttachment, enter_submits, format_quote_text,
    parse_command_line, reference_tokens, splice_utf16,
};
use leptos::prelude::*;
use web_sys::{DragEvent, HtmlInputElement};

fn file_list_values(files: Option<web_sys::FileList>) -> Vec<web_sys::File> {
    let Some(files) = files else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for index in 0..files.length() {
        if let Some(file) = files.item(index) {
            values.push(file);
        }
    }
    values
}

fn attachment_state(state: &AttachmentUploadState) -> String {
    match state {
        AttachmentUploadState::Reading => "reading".into(),
        AttachmentUploadState::Uploading { loaded } => format!("uploading {loaded} bytes"),
        AttachmentUploadState::Ready => "ready".into(),
        AttachmentUploadState::Failed { message } => format!("failed: {message}"),
        AttachmentUploadState::Cancelled => "cancelled".into(),
    }
}

fn utf16_len_for_quote(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf16_slice_for_quote(text: &str, start: usize, end: usize) -> String {
    // The splice call performs exact boundary validation. This display-side
    // selection copy is best-effort and never interprets the result as markup.
    let mut units = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let next = units + ch.len_utf16();
        if next > start && units < end {
            out.push(ch);
        }
        units = next;
    }
    out
}

#[component]
fn AttachmentChip(
    attachment: ComposerAttachment,
    on_remove: UnsyncCallback<String>,
    on_retry: UnsyncCallback<String>,
) -> impl IntoView {
    let id = attachment.id.clone();
    let retry_id = attachment.id.clone();
    let retryable = matches!(
        attachment.state,
        AttachmentUploadState::Failed { .. } | AttachmentUploadState::Cancelled
    );
    let state = attachment_state(&attachment.state);
    view! {
        <li class="dsh-attachment" data-state=state.clone()>
            <span class="dsh-attachment-name">{attachment.name}</span>
            <span class="dsh-attachment-state">{state.clone()}</span>
            <button type="button" hidden=!retryable aria-label="Retry attachment upload" on:click=move |_| on_retry.run(retry_id.clone())>
                "Retry"
            </button>
            <button type="button" aria-label="Remove attachment" on:click=move |_| on_remove.run(id.clone())>
                "×"
            </button>
        </li>
    }
}

/// Controlled composer. Enter submits, Shift+Enter inserts a newline, and IME
/// composition is never treated as submission.
#[component]
pub fn ComposerPanel(
    text: RwSignal<String>,
    attachments: ReadSignal<Vec<ComposerAttachment>>,
    busy: ReadSignal<bool>,
    on_submit: UnsyncCallback<()>,
    on_cancel: UnsyncCallback<()>,
    on_files: UnsyncCallback<Vec<web_sys::File>>,
    on_remove_attachment: UnsyncCallback<String>,
    on_retry_attachment: UnsyncCallback<String>,
) -> impl IntoView {
    let file_input = NodeRef::<leptos::html::Input>::new();
    let textarea_ref = NodeRef::<leptos::html::Textarea>::new();
    let command_name =
        move || text.with(|value| parse_command_line(value).map(|(name, _)| name.to_owned()));
    let has_command = move || command_name().is_some();
    let references = move || text.with(|value| reference_tokens(value));
    let quote_selection = move |_| {
        let Some(area) = textarea_ref.get() else {
            return;
        };
        let value = text.get_untracked();
        let mut start = area.selection_start().ok().flatten().unwrap_or(0) as usize;
        let mut end = area.selection_end().ok().flatten().unwrap_or(0) as usize;
        if start == end {
            start = 0;
            end = utf16_len_for_quote(&value);
        }
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        let selected = utf16_slice_for_quote(&value, start, end);
        if selected.trim().is_empty() {
            return;
        }
        let quoted = format_quote_text(&selected);
        if let Some(next) = splice_utf16(&value, start, end, &quoted) {
            text.set(next);
        }
    };
    let choose_files = move |_| {
        if let Some(input) = file_input.get() {
            input.click();
        }
    };
    view! {
        <section
            class="dsh-composer"
            aria-label="Composer"
            on:dragover=move |event: DragEvent| event.prevent_default()
            on:drop=move |event: DragEvent| {
                event.prevent_default();
                let values = file_list_values(event.data_transfer().and_then(|transfer| transfer.files()));
                if !values.is_empty() {
                    on_files.run(values);
                }
            }
        >
            <Show when=has_command>
                <div class="dsh-command-claim" aria-live="polite">
                    <span class="dsh-command-chip">{move || format!("/{}", command_name().unwrap_or_default())}</span>
                    <span>"Host command claim"</span>
                </div>
            </Show>
            <Show when=move || !references().is_empty()>
                <ul class="dsh-reference-chips" aria-label="References">
                    <For
                        each=references
                        key=|token| token.clone()
                        children=|token| view! { <li>{token}</li> }
                    />
                </ul>
            </Show>
            <Show when=move || !attachments.with(Vec::is_empty)>
                <ul class="dsh-attachments">
                    <For
                        each=move || attachments.get()
                        key=|attachment| attachment.id.clone()
                        children=move |attachment| view! { <AttachmentChip attachment=attachment on_remove=on_remove_attachment on_retry=on_retry_attachment/> }
                    />
                </ul>
            </Show>
            <textarea
                node_ref=textarea_ref
                bind:value=text
                rows=4
                placeholder="Message DeepSeek Harness"
                aria-label="Message"
                on:keydown=move |event: web_sys::KeyboardEvent| {
                    if enter_submits(&event.key(), event.shift_key(), event.is_composing()) {
                        event.prevent_default();
                        on_submit.run(());
                    }
                }
                on:paste=move |event| {
                    let Some(clipboard) = event.clipboard_data() else { return };
                    let values = file_list_values(clipboard.files());
                    if !values.is_empty() {
                        event.prevent_default();
                        on_files.run(values);
                    }
                }
            ></textarea>
            <input
                node_ref=file_input
                type="file"
                multiple
                class="dsh-visually-hidden"
                on:change=move |event| {
                    let input = event_target::<HtmlInputElement>(&event);
                    let values = file_list_values(input.files());
                    if !values.is_empty() {
                        on_files.run(values);
                    }
                    input.set_value("");
                }
            />
            <div class="dsh-composer-actions">
                <button type="button" on:click=choose_files>"Attach"</button>
                <button type="button" on:click=quote_selection>"Quote"</button>
                <span class="dsh-composer-hint">"Enter to send · Shift+Enter for a newline"</span>
                <Show
                    when=move || busy.get()
                    fallback=move || view! {
                        <button type="button" class="dsh-primary" on:click=move |_| on_submit.run(())>"Send"</button>
                    }
                >
                    <button type="button" class="dsh-danger" on:click=move |_| on_cancel.run(())>"Cancel"</button>
                </Show>
            </div>
        </section>
    }
}
