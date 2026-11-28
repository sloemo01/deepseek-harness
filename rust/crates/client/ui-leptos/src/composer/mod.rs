//! Browser composer, attachment chips, picker, paste, and drag-drop surface.

use dsh_client_ui_core::{
    composer::{
        AttachmentUploadState, ComposerAttachment, enter_submits, format_quote_text,
        parse_command_line, reference_tokens, splice_utf16,
    },
    locale::PresentationCopy,
};
use dsh_client_ui_core::locale::{BrowserChromeCopy, interpolate};
use leptos::prelude::*;
use web_sys::{DragEvent, HtmlInputElement};

use crate::platform::{localized_copy, use_message_catalog};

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

/// Stable machine-facing state token. User-visible state comes from the typed
/// locale catalog instead of reusing this value as English copy.
fn attachment_state_name(state: &AttachmentUploadState) -> &'static str {
fn attachment_state_key(state: &AttachmentUploadState) -> &'static str {
    match state {
        AttachmentUploadState::Reading => "reading",
        AttachmentUploadState::Uploading { .. } => "uploading",
        AttachmentUploadState::Ready => "ready",
        AttachmentUploadState::Failed { .. } => "failed",
        AttachmentUploadState::Cancelled => "cancelled",
    }
}

fn attachment_state_copy(state: &AttachmentUploadState) -> PresentationCopy {
    match state {
        AttachmentUploadState::Reading => PresentationCopy::Loading,
        AttachmentUploadState::Uploading { .. } => PresentationCopy::AttachmentUploading,
        AttachmentUploadState::Ready => PresentationCopy::AttachmentReady,
        AttachmentUploadState::Failed { .. } => PresentationCopy::AttachmentUploadFailed,
        AttachmentUploadState::Cancelled => PresentationCopy::AttachmentCancelled,
fn attachment_state_label(state: &AttachmentUploadState, copy: &BrowserChromeCopy) -> String {
    match state {
        AttachmentUploadState::Reading => copy.attachment_reading.clone(),
        AttachmentUploadState::Uploading { loaded } => interpolate(
            &copy.attachment_uploading,
            &[("loaded", loaded.to_string().as_str())],
        ),
        AttachmentUploadState::Ready => copy.attachment_ready.clone(),
        AttachmentUploadState::Failed { message } => {
            interpolate(&copy.attachment_failed, &[("message", message)])
        }
        AttachmentUploadState::Cancelled => copy.attachment_cancelled.clone(),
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
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
    on_remove: UnsyncCallback<String>,
    on_retry: UnsyncCallback<String>,
) -> impl IntoView {
    let id = attachment.id.clone();
    let retry_id = attachment.id.clone();
    let retryable = matches!(
        attachment.state,
        AttachmentUploadState::Failed { .. } | AttachmentUploadState::Cancelled
    );
    let catalog = use_message_catalog();
    let state_name = attachment_state_name(&attachment.state);
    let state_copy = attachment_state_copy(&attachment.state);
    let state_text = localized_copy(catalog, state_copy);
    let retry_text = localized_copy(catalog, PresentationCopy::Retry);
    let retry_name = attachment.name.clone();
    let retry_label = move || {
        catalog.with(|catalog| {
            PresentationCopy::AttachmentRetry
                .resolve_with(catalog, &[("name", retry_name.as_str())])
        })
    };
    let remove_name = attachment.name.clone();
    let remove_label = move || {
        catalog.with(|catalog| {
            PresentationCopy::AttachmentRemove
                .resolve_with(catalog, &[("name", remove_name.as_str())])
        })
    };
    view! {
        <li class="dsh-attachment" data-state=state_name>
            <span class="dsh-attachment-name">{attachment.name}</span>
            <span class="dsh-attachment-state">{state_text}</span>
            <button type="button" hidden=!retryable aria-label=retry_label on:click=move |_| on_retry.run(retry_id.clone())>
                {retry_text}
            </button>
            <button type="button" aria-label=remove_label on:click=move |_| on_remove.run(id.clone())>
    let state_key = attachment_state_key(&attachment.state);
    let attachment_name = attachment.name.clone();
    let retry_name = attachment.name.clone();
    let remove_name = attachment.name.clone();
    view! {
        <li class="dsh-attachment" data-state=state_key>
            <span class="dsh-attachment-name">{attachment.name}</span>
            <span class="dsh-attachment-state">{move || copy.with(|copy| attachment_state_label(&attachment.state, copy))}</span>
            <button type="button" hidden=!retryable aria-label=move || copy.with(|copy| interpolate(&copy.retry_upload, &[("name", retry_name.as_str())])) on:click=move |_| on_retry.run(retry_id.clone())>
                {move || copy.with(|copy| interpolate(&copy.retry_upload, &[("name", attachment_name.as_str())]))}
            </button>
            <button type="button" aria-label=move || copy.with(|copy| interpolate(&copy.remove_file, &[("name", remove_name.as_str())])) on:click=move |_| on_remove.run(id.clone())>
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
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
    on_submit: UnsyncCallback<()>,
    on_cancel: UnsyncCallback<()>,
    on_files: UnsyncCallback<Vec<web_sys::File>>,
    on_remove_attachment: UnsyncCallback<String>,
    on_retry_attachment: UnsyncCallback<String>,
) -> impl IntoView {
    let file_input = NodeRef::<leptos::html::Input>::new();
    let textarea_ref = NodeRef::<leptos::html::Textarea>::new();
    let catalog = use_message_catalog();
    let commands_text = localized_copy(catalog, PresentationCopy::ComposerCommands);
    let commands_label = localized_copy(catalog, PresentationCopy::ComposerCommands);
    let quote_text = localized_copy(catalog, PresentationCopy::ComposerQuote);
    let quote_label = localized_copy(catalog, PresentationCopy::ComposerQuote);
    let attachments_label = localized_copy(catalog, PresentationCopy::AttachmentPending);
    let placeholder = localized_copy(catalog, PresentationCopy::ComposerPlaceholderDefault);
    let placeholder_label = localized_copy(catalog, PresentationCopy::ComposerPlaceholderDefault);
    let send_text = localized_copy(catalog, PresentationCopy::Send);
    let send_label = localized_copy(catalog, PresentationCopy::Send);
    let stop_text = localized_copy(catalog, PresentationCopy::Stop);
    let stop_label = localized_copy(catalog, PresentationCopy::Stop);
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
            aria-label=move || copy.with(|copy| copy.composer_region.clone())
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
                </div>
            </Show>
            <Show when=move || !references().is_empty()>
                <ul class="dsh-reference-chips">
                    <span>{move || copy.with(|copy| copy.composer_host_command_claim.clone())}</span>
                </div>
            </Show>
            <Show when=move || !references().is_empty()>
                <ul class="dsh-reference-chips" aria-label=move || copy.with(|copy| copy.composer_references.clone())>
                    <For
                        each=references
                        key=|token| token.clone()
                        children=|token| view! { <li>{token}</li> }
                    />
                </ul>
            </Show>
            <Show when=move || !attachments.with(Vec::is_empty)>
                <ul class="dsh-attachments" aria-label=attachments_label>
                    <For
                        each=move || attachments.get()
                        key=|attachment| attachment.id.clone()
                        children=move |attachment| view! { <AttachmentChip attachment=attachment copy=copy on_remove=on_remove_attachment on_retry=on_retry_attachment/> }
                    />
                </ul>
            </Show>
            <textarea
                node_ref=textarea_ref
                bind:value=text
                rows=4
                placeholder=placeholder
                aria-label=placeholder_label
                placeholder=move || copy.with(|copy| copy.composer_placeholder.clone())
                aria-label=move || copy.with(|copy| copy.composer_message.clone())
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
                <button type="button" aria-label=commands_label on:click=choose_files>{commands_text}</button>
                <button type="button" aria-label=quote_label on:click=quote_selection>{quote_text}</button>
                <Show
                    when=move || busy.get()
                    fallback=move || view! {
                        <button type="button" class="dsh-primary" aria-label=send_label on:click=move |_| on_submit.run(())>{send_text}</button>
                    }
                >
                    <button type="button" class="dsh-danger" aria-label=stop_label on:click=move |_| on_cancel.run(())>{stop_text}</button>
                <button type="button" on:click=choose_files>{move || copy.with(|copy| copy.attach.clone())}</button>
                <button type="button" on:click=quote_selection>{move || copy.with(|copy| copy.composer_quote.clone())}</button>
                <span class="dsh-composer-hint">{move || copy.with(|copy| copy.composer_hint.clone())}</span>
                <Show
                    when=move || busy.get()
                    fallback=move || view! {
                        <button type="button" class="dsh-primary" on:click=move |_| on_submit.run(())>{move || copy.with(|copy| copy.send.clone())}</button>
                    }
                >
                    <button type="button" class="dsh-danger" on:click=move |_| on_cancel.run(())>{move || copy.with(|copy| copy.stop.clone())}</button>
                </Show>
            </div>
        </section>
    }
}
