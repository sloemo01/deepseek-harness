//! Browser composer, attachment chips, picker, paste, and drag-drop surface.

use dsh_client_ui_core::composer::{
    AttachmentUploadState, ComposerAttachment, enter_submits, parse_command_line, reference_tokens,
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

#[component]
fn AttachmentChip(
    attachment: ComposerAttachment,
    on_remove: UnsyncCallback<String>,
) -> impl IntoView {
    let id = attachment.id.clone();
    let state = attachment_state(&attachment.state);
    view! {
        <li class="dsh-attachment" data-state=state.clone()>
            <span class="dsh-attachment-name">{attachment.name}</span>
            <span class="dsh-attachment-state">{state.clone()}</span>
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
) -> impl IntoView {
    let file_input = NodeRef::<leptos::html::Input>::new();
    let command_name =
        move || text.with(|value| parse_command_line(value).map(|(name, _)| name.to_owned()));
    let has_command = move || command_name().is_some();
    let references = move || text.with(|value| reference_tokens(value));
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
                        children=move |attachment| view! { <AttachmentChip attachment=attachment on_remove=on_remove_attachment/> }
                    />
                </ul>
            </Show>
            <textarea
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
