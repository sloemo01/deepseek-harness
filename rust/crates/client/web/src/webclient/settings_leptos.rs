//! Leptos browser adapter for the platform-neutral settings lane.

use leptos::prelude::*;

use serde_json::json;

use super::settings::{
    ACCOUNT_WATCH_ENDPOINT, AGENT_PRESET_SETTINGS_NS, AccountClientMetadata, AccountUpdate,
    BrowserSettingsController, BrowserSettingsSnapshot, FetchSettingsTransport, ModelSelection,
    credential_refs_for_snapshot,
};
use crate::webclient::transport::websocket::BrowserWebSocketMux;

pub type BrowserWebSettingsController = BrowserSettingsController<FetchSettingsTransport>;

fn publish(snapshot: RwSignal<BrowserSettingsSnapshot>, controller: &BrowserWebSettingsController) {
    snapshot.set(controller.snapshot());
}

fn client_metadata() -> AccountClientMetadata {
    AccountClientMetadata {
        version: env!("CARGO_PKG_VERSION").into(),
        locale: web_sys::window()
            .and_then(|window| window.navigator().language())
            .unwrap_or_else(|| "en".into()),
        timezone_offset_seconds: -(js_sys::Date::new_0().get_timezone_offset() as i64) * 60,
    }
}

fn callback_origin() -> String {
    web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .unwrap_or_else(|| "http://localhost".into())
}

fn selected_document_json(snapshot: &BrowserSettingsSnapshot) -> String {
    let Some(settings) = &snapshot.settings else {
        return String::new();
    };
    let selected = snapshot
        .selected_namespace
        .clone()
        .or_else(|| settings.namespaces.first().map(|row| row.ns.clone()));
    settings
        .namespaces
        .iter()
        .find(|row| Some(&row.ns) == selected.as_ref())
        .and_then(|row| row.user.clone().or_else(|| Some(row.value.clone())))
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_default()
}

fn selection_from_catalog(
    snapshot: &BrowserSettingsSnapshot,
    encoded: &str,
) -> Option<ModelSelection> {
    let (provider, model) = encoded.split_once('/')?;
    let catalog = snapshot.catalog.as_ref()?;
    let group = catalog.groups.iter().find(|group| group.id == provider)?;
    let row = group.models.iter().find(|row| row.id == model)?;
    Some(ModelSelection {
        provider: provider.to_owned(),
        model: model.to_owned(),
        reasoning_effort: row
            .reasoning
            .as_ref()
            .and_then(|reasoning| reasoning.get("defaultEffort"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
    })
}

#[component]
pub fn SettingsDocumentPanel(
    controller: BrowserWebSettingsController,
    snapshot: RwSignal<BrowserSettingsSnapshot>,
) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let namespaces =
        move || snapshot.with(|state| state.settings.clone().unwrap_or_default().namespaces);
    let selected =
        move || snapshot.with(|state| state.selected_namespace.clone().unwrap_or_default());
    let ensure_draft = {
        let controller = controller.clone();
        move |_| {
            if draft.get_untracked().is_empty() {
                let state = snapshot.get_untracked();
                let text = selected_document_json(&state);
                draft.set(text.clone());
                let _ = controller.set_document_draft(text);
            }
        }
    };
    let change_namespace = {
        let controller = controller.clone();
        move |event| {
            let value = event_target_value(&event);
            controller.select_namespace(value);
            draft.set(String::new());
            publish(snapshot, &controller);
        }
    };
    let edit_draft = {
        let controller = controller.clone();
        move |event| {
            let value = event_target_value(&event);
            draft.set(value.clone());
            let _ = controller.set_document_draft(value);
        }
    };
    let save_update = {
        let controller = controller.clone();
        move |_| {
            let controller = controller.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = controller.update_settings_document(None).await {
                    controller.record_settings_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    let save_replace = {
        let controller = controller.clone();
        move |_| {
            let controller = controller.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = controller.replace_settings_document(None).await {
                    controller.record_settings_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    let open_document = {
        let controller = controller.clone();
        move |_| {
            let controller = controller.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = controller.open_settings_document().await;
                publish(snapshot, &controller);
            });
        }
    };
    view! {
        <section class="dsh-settings-document-panel" data-panel="settings-document">
            <h2>"Settings document"</h2>
            <label>"Namespace"
                <select prop:value=selected on:change=change_namespace>
                    <For each=namespaces key=|row| row.ns.clone() children=move |row| {
                        let value = row.ns.clone();
                        view! { <option value=value.clone()>{value.clone()}</option> }
                    }/>
                </select>
            </label>
            <textarea rows=16 bind:value=draft on:input=edit_draft on:focus=ensure_draft aria-label="Settings user JSON"></textarea>
            <div class="dsh-settings-actions">
                <button type="button" on:click=save_update>"Update"</button>
                <button type="button" on:click=save_replace>"Replace"</button>
                <button type="button" on:click=open_document>"Open document"</button>
            </div>
            <Show when=move || snapshot.with(|state| state.settings_error.is_some())>
                <p role="alert">{move || snapshot.with(|state| state.settings_error.clone().unwrap_or_default())}</p>
            </Show>
        </section>
    }
}

#[component]
pub fn ModelCatalogPanel(
    controller: BrowserWebSettingsController,
    snapshot: RwSignal<BrowserSettingsSnapshot>,
    session_id: String,
) -> impl IntoView {
    let choose = {
        let controller = controller.clone();
        let session_id = session_id.clone();
        move |event| {
            let encoded = event_target_value(&event);
            let Some(selection) = selection_from_catalog(&snapshot.get_untracked(), &encoded)
            else {
                return;
            };
            let controller = controller.clone();
            let session_id = session_id.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = controller.select_model(&session_id, selection).await {
                    controller.record_catalog_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    let groups = move || snapshot.with(|state| state.catalog.clone().unwrap_or_default().groups);
    view! {
        <section class="dsh-model-catalog-panel" data-panel="model-catalog">
            <h2>"Model"</h2>
            <select aria-label="Session model" on:change=choose>
                <For each=groups key=|group| group.id.clone() children=move |group| {
                    let models = group.models.clone();
                    let group_id = group.id.clone();
                    view! {
                        <optgroup label=group.name.clone()>
                            <For each=move || models.clone() key=|model| model.id.clone() children={
                                let group_id = group_id.clone();
                                move |model| {
                                    let value = format!("{}/{}", group_id, model.id);
                                    view! { <option value=value>{model.name}</option> }
                                }
                            }/>
                        </optgroup>
                    }
                }/>
            </select>
            <p>{move || snapshot.with(|state| state.selected_model.as_ref().map(|selection| format!("{} / {}", selection.provider, selection.model)).unwrap_or_default())}</p>
        </section>
    }
}

#[component]
fn CredentialRow(
    controller: BrowserWebSettingsController,
    snapshot: RwSignal<BrowserSettingsSnapshot>,
    reference: String,
    configured: bool,
    masked: Option<String>,
) -> impl IntoView {
    let secret = RwSignal::new(String::new());
    let save = {
        let controller = controller.clone();
        let reference = reference.clone();
        move |_| {
            let refs = credential_refs_for_snapshot(&snapshot.get_untracked());
            let controller = controller.clone();
            let reference = reference.clone();
            let value = secret.get_untracked();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = controller.save_credential(&reference, &value, &refs).await {
                    controller.record_credential_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    let remove = {
        let controller = controller.clone();
        let reference = reference.clone();
        move |_| {
            let refs = credential_refs_for_snapshot(&snapshot.get_untracked());
            let controller = controller.clone();
            let reference = reference.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = controller.remove_credential(&reference, &refs).await {
                    controller.record_credential_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    view! {
        <li data-reference=reference.clone()>
            <span>{reference.clone()}</span>
            <span>{if configured { "configured" } else { "missing" }}</span>
            <span>{masked.unwrap_or_default()}</span>
            <input type="password" autocomplete="off" bind:value=secret aria-label="Credential secret"/>
            <button type="button" on:click=save>"Save key"</button>
            <button type="button" on:click=remove>"Remove"</button>
        </li>
    }
}

#[component]
pub fn CredentialsAccountPanel(
    controller: BrowserWebSettingsController,
    snapshot: RwSignal<BrowserSettingsSnapshot>,
) -> impl IntoView {
    let rows =
        move || snapshot.with(|state| state.credentials.clone().into_iter().collect::<Vec<_>>());
    let sign_in = {
        let controller = controller.clone();
        move |_| {
            let controller = controller.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let client = client_metadata();
                let _ = controller
                    .account_sign_in(&client, &callback_origin())
                    .await;
                publish(snapshot, &controller);
            });
        }
    };
    let sign_out = {
        let controller = controller.clone();
        move |_| {
            let controller = controller.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let client = client_metadata();
                if let Err(error) = controller.account_sign_out(&client).await {
                    controller.record_account_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    view! {
        <section class="dsh-credentials-account-panel" data-panel="credentials-account">
            <h2>"Credentials and account"</h2>
            <ul>
                <For each=rows key=|(reference, _)| reference.clone() children=move |(reference, info)| {
                    view! { <CredentialRow controller=controller.clone() snapshot=snapshot reference=reference configured=info.configured masked=info.masked/> }
                }/>
            </ul>
            <button type="button" on:click=sign_in>"Sign in"</button>
            <button type="button" on:click=sign_out>"Sign out"</button>
            <p>{move || snapshot.with(|state| state.account.as_ref().map(|account| account.status.clone()).unwrap_or_else(|| if state.account_profile.is_some() { "credential-stored".into() } else { "signed-out".into() }))}</p>
            <Show when=move || snapshot.with(|state| state.account_error.is_some())>
                <p role="alert">{move || snapshot.with(|state| state.account_error.clone().unwrap_or_default())}</p>
            </Show>
        </section>
    }
}

#[component]
pub fn AgentPresetPanel(
    controller: BrowserWebSettingsController,
    snapshot: RwSignal<BrowserSettingsSnapshot>,
    session_id: String,
) -> impl IntoView {
    let rows = move || snapshot.with(|state| state.presets.clone().unwrap_or_default().presets);
    let select = {
        let controller = controller.clone();
        let session_id = session_id.clone();
        move |event| {
            let preset = event_target_value(&event);
            let controller = controller.clone();
            let session_id = session_id.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = controller.select_agent_preset(&session_id, &preset).await {
                    controller.record_preset_error(error.message);
                }
                if let Err(error) = controller.read_agent_preset(&preset).await {
                    controller.record_preset_error(error.message);
                }
                publish(snapshot, &controller);
            });
        }
    };
    let make_default = {
        let controller = controller.clone();
        move |event| {
            let preset = event_target_value(&event);
            let controller = controller.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let _ = controller.make_agent_preset_default(&preset, None).await;
                publish(snapshot, &controller);
            });
        }
    };
    view! {
        <section class="dsh-agent-preset-panel" data-panel="agent-presets" data-settings-namespace=AGENT_PRESET_SETTINGS_NS>
            <h2>"Agent preset"</h2>
            <select aria-label="Agent preset" on:change=select>
                <For each=rows.clone() key=|row| row.id.clone() children=move |row| {
                    let id = row.id.clone();
                    view! { <option value=id.clone() disabled=row.broken.is_some()>{row.name.clone().unwrap_or_else(|| row.id.clone())}</option> }
                }/>
            </select>
            <select aria-label="Default agent preset" on:change=make_default>
                <For each=rows key=|row| row.id.clone() children=move |row| {
                    let id = row.id.clone();
                    view! { <option value=id.clone() disabled=row.broken.is_some()>{row.name.clone().unwrap_or_else(|| row.id.clone())}</option> }
                }/>
            </select>
            <Show when=move || snapshot.with(|state| state.preset_document.is_some())>
                <pre class="dsh-agent-preset-document">{move || snapshot.with(|state| state.preset_document.as_ref().map(|document| document.content.clone()).unwrap_or_default())}</pre>
            </Show>
            <Show when=move || snapshot.with(|state| state.preset_error.is_some())>
                <p role="alert">{move || snapshot.with(|state| state.preset_error.clone().unwrap_or_default())}</p>
            </Show>
        </section>
    }
}

fn spawn_account_watch(
    controller: BrowserWebSettingsController,
    snapshot: RwSignal<BrowserSettingsSnapshot>,
    websocket_url: String,
) {
    wasm_bindgen_futures::spawn_local(async move {
        let mux = BrowserWebSocketMux::new(websocket_url, true);
        let mut stream = match mux
            .open(ACCOUNT_WATCH_ENDPOINT, json!({ "args": {} }))
            .await
        {
            Ok(stream) => stream,
            Err(error) => {
                controller.record_account_error(error.to_string());
                publish(snapshot, &controller);
                return;
            }
        };
        loop {
            match stream.next().await {
                Ok(Some(Some(value))) => match serde_json::from_value::<AccountUpdate>(value) {
                    Ok(update) => {
                        if let Err(error) = controller.apply_account_update(update) {
                            controller.record_account_error(error.message);
                        }
                        publish(snapshot, &controller);
                    }
                    Err(error) => {
                        controller.record_account_error(format!("invalid account update: {error}"));
                        publish(snapshot, &controller);
                    }
                },
                Ok(Some(None)) => {}
                Ok(None) => break,
                Err(error) => {
                    controller.record_account_error(error.to_string());
                    publish(snapshot, &controller);
                    break;
                }
            }
        }
    });
}

/// Browser-native settings surface composed from independent panels. Boot code
/// mounts this component and supplies the active Session id; all product logic
/// and protocol payloads stay in `webclient::settings`.
#[component]
pub fn BrowserSettingsPanels(
    session_id: String,
    #[prop(optional)] websocket_url: Option<String>,
) -> impl IntoView {
    let controller = BrowserWebSettingsController::new(FetchSettingsTransport::new());
    let snapshot = RwSignal::new(controller.snapshot());
    {
        let controller = controller.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = controller.load_settings().await;
            let _ = controller.load_model_catalog().await;
            let refs = credential_refs_for_snapshot(&controller.snapshot());
            let _ = controller.load_credentials(&refs).await;
            let _ = controller.load_agent_presets().await;
            let client = client_metadata();
            let _ = controller.load_account_details(&client).await;
            publish(snapshot, &controller);
        });
    }
    if let Some(websocket_url) = websocket_url {
        spawn_account_watch(controller.clone(), snapshot, websocket_url);
    }
    let open_settings = {
        let controller = controller.clone();
        move |_| {
            controller.set_open(true);
            publish(snapshot, &controller);
        }
    };
    let close_settings = {
        let controller = controller.clone();
        move |_| {
            controller.set_open(false);
            publish(snapshot, &controller);
        }
    };
    view! {
        <div class="dsh-settings-surface">
            <button type="button" data-action="settings-open" on:click=open_settings>"Settings"</button>
            <div class="dsh-settings-modal" role="dialog" aria-modal="true" aria-label="Settings" hidden=move || !snapshot.with(|state| state.open)>
                <button type="button" data-action="settings-close" on:click=close_settings>"Close"</button>
                <SettingsDocumentPanel controller=controller.clone() snapshot=snapshot/>
                <ModelCatalogPanel controller=controller.clone() snapshot=snapshot session_id=session_id.clone()/>
                <CredentialsAccountPanel controller=controller.clone() snapshot=snapshot/>
                <AgentPresetPanel controller=controller snapshot=snapshot session_id=session_id/>
            </div>
        </div>
    }
}
