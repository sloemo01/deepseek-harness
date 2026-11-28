//! Workspace picker and session navigation adapters.

use dsh_client_ui_core::conversation::SessionSummary;
use dsh_client_ui_core::locale::{BrowserChromeCopy, PresentationCopy};
use dsh_client_ui_core::workspace::WorkspaceView;
use leptos::prelude::*;

use crate::platform::use_message_catalog;

fn session_title(session: &SessionSummary) -> String {
    session
        .projections
        .as_ref()
        .and_then(|values| values.pointer("/values/title"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| session.cwd.clone())
        .unwrap_or_else(|| session.session_id.chars().take(12).collect())
}

#[component]
fn SessionRow(
    session: SessionSummary,
    selected: bool,
    archived: bool,
    pinned: bool,
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
    on_select: UnsyncCallback<String>,
    on_archive: UnsyncCallback<String>,
    on_pin: UnsyncCallback<String>,
    on_rename: UnsyncCallback<String>,
) -> impl IntoView {
    let id = session.session_id.clone();
    let select_id = id.clone();
    let archive_id = id.clone();
    let pin_id = id.clone();
    let rename_id = id.clone();
    let title = session_title(&session);
    let catalog = use_message_catalog();
    view! {
        <li class=if selected { "dsh-session-row dsh-selected" } else { "dsh-session-row" }>
            <button type="button" class="dsh-session-main" on:click=move |_| on_select.run(select_id.clone())>
                <span class="dsh-session-title">{title}</span>
                <span class="dsh-session-meta">
                    {move || copy.with(|copy| {
                        if session.running {
                            copy.status_running.clone()
                        } else if session.blank {
                            copy.session_new.clone()
                        } else {
                            copy.status_idle.clone()
                        }
                    })}
                    {move || pinned.then(|| {
                        let separator = catalog.with(|catalog| PresentationCopy::ListSeparator.resolve(catalog));
                        format!("{}{}", separator, copy.with(|copy| copy.row_pinned.clone()))
                    })}
                    {move || archived.then(|| {
                        let separator = catalog.with(|catalog| PresentationCopy::ListSeparator.resolve(catalog));
                        format!("{}{}", separator, copy.with(|copy| copy.row_archived.clone()))
                    })}
                </span>
            </button>
            <span class="dsh-session-actions">
                <button
                    type="button"
                    title=move || copy.with(|copy| copy.rename_session_title.clone())
                    aria-label=move || copy.with(|copy| copy.rename_session_title.clone())
                    on:click=move |_| on_rename.run(rename_id.clone())
                >
                    {move || copy.with(|copy| copy.rename.clone())}
                </button>
                <button
                    type="button"
                    title=move || copy.with(|copy| if pinned { copy.unpin.clone() } else { copy.pin.clone() })
                    aria-label=move || copy.with(|copy| if pinned { copy.unpin.clone() } else { copy.pin.clone() })
                    on:click=move |_| on_pin.run(pin_id.clone())
                >
                    {move || copy.with(|copy| if pinned { copy.unpin.clone() } else { copy.pin.clone() })}
                </button>
                <button
                    type="button"
                    title=move || copy.with(|copy| if archived { copy.unarchive.clone() } else { copy.archive.clone() })
                    aria-label=move || copy.with(|copy| if archived { copy.unarchive.clone() } else { copy.archive.clone() })
                    on:click=move |_| on_archive.run(archive_id.clone())
                >
                    {move || copy.with(|copy| if archived { copy.unarchive.clone() } else { copy.archive.clone() })}
                </button>
            </span>
        </li>
    }
}

/// Workspace picker plus grouped Session navigation. Shell routing is pure:
/// selecting rows writes the selection signals supplied by the composition root.
#[component]
pub fn WorkspaceNavigator(
    workspaces: ReadSignal<Vec<WorkspaceView>>,
    sessions: ReadSignal<Vec<SessionSummary>>,
    archived_session_ids: ReadSignal<Vec<String>>,
    pinned_session_ids: ReadSignal<Vec<String>>,
    selected_workspace: RwSignal<Option<String>>,
    selected_session: RwSignal<Option<String>>,
    #[prop(into)] copy: Signal<BrowserChromeCopy>,
    on_create_workspace: UnsyncCallback<String>,
    on_rename_workspace: UnsyncCallback<String>,
    on_new_session: UnsyncCallback<()>,
    on_rename_session: UnsyncCallback<String>,
    on_archive_session: UnsyncCallback<String>,
    on_pin_session: UnsyncCallback<String>,
) -> impl IntoView {
    let workspace_path = RwSignal::new(String::new());
    let visible_sessions = move || {
        let selected_id = selected_workspace.get();
        let workspace = selected_id.as_ref().and_then(|id| {
            workspaces.with(|items| items.iter().find(|item| &item.workspace_id == id).cloned())
        });
        sessions.with(|items| {
            let mut visible = items
                .iter()
                .filter(|session| {
                    workspace
                        .as_ref()
                        .is_none_or(|workspace| workspace.session_ids.contains(&session.session_id))
                })
                .cloned()
                .collect::<Vec<_>>();
            let archived = archived_session_ids.get();
            let pinned = pinned_session_ids.get();
            visible.sort_by_key(|session| {
                let manual_position = workspace.as_ref().and_then(|workspace| {
                    workspace
                        .session_ids
                        .iter()
                        .position(|id| id == &session.session_id)
                });
                (
                    archived.contains(&session.session_id) as usize,
                    usize::from(!pinned.contains(&session.session_id)),
                    manual_position.unwrap_or(usize::MAX),
                )
            });
            visible
        })
    };
    view! {
        <aside class="dsh-workspace-nav" aria-label=move || copy.with(|copy| copy.workspace_navigation.clone())>
            <div class="dsh-nav-heading">
                <h2>{move || copy.with(|copy| copy.workspaces.clone())}</h2>
            </div>
            <div class="dsh-workspace-create">
                <input
                    bind:value=workspace_path
                    placeholder=move || copy.with(|copy| copy.workspace_path_placeholder.clone())
                    aria-label=move || copy.with(|copy| copy.workspace_path.clone())
                />
                <button type="button" aria-label=move || copy.with(|copy| copy.add_workspace.clone()) on:click=move |_| {
                    let path = workspace_path.get();
                    if !path.trim().is_empty() {
                        workspace_path.set(String::new());
                        on_create_workspace.run(path);
                    }
                }>{move || copy.with(|copy| copy.add_workspace.clone())}</button>
            </div>
            <ul class="dsh-workspace-list">
                <For
                    each=move || workspaces.get()
                    key=|workspace| workspace.workspace_id.clone()
                    children=move |workspace| {
                        let id = workspace.workspace_id.clone();
                        let rename_id = id.clone();
                        let selected = selected_workspace.get().as_deref() == Some(id.as_str());
                        view! {
                            <li class=if selected { "dsh-workspace-row dsh-selected" } else { "dsh-workspace-row" }>
                                <button type="button" on:click=move |_| {
                                    selected_workspace.set(Some(id.clone()));
                                    selected_session.set(None);
                                }>
                                    <strong>{workspace.title}</strong>
                                    <small>{workspace.path}</small>
                                </button>
                                <button
                                    type="button"
                                    title=move || copy.with(|copy| copy.rename_workspace_title.clone())
                                    aria-label=move || copy.with(|copy| copy.rename_workspace_title.clone())
                                    on:click=move |_| on_rename_workspace.run(rename_id.clone())
                                >
                                    {move || copy.with(|copy| copy.rename.clone())}
                                </button>
                            </li>
                        }
                    }
                />
            </ul>
            <div class="dsh-nav-heading">
                <h2>{move || copy.with(|copy| copy.sessions.clone())}</h2>
                <button type="button" aria-label=move || copy.with(|copy| copy.new_session.clone()) on:click=move |_| on_new_session.run(())>
                    {move || copy.with(|copy| copy.new_session.clone())}
                </button>
            </div>
            <ul class="dsh-session-list">
                <For
                    each=visible_sessions
                    key=|session| session.session_id.clone()
                    children=move |session| {
                        let id = session.session_id.clone();
                        view! {
                            <SessionRow
                                session=session
                                selected=selected_session.get().as_deref() == Some(id.as_str())
                                archived=archived_session_ids.with(|ids| ids.contains(&id))
                                pinned=pinned_session_ids.with(|ids| ids.contains(&id))
                                copy=copy
                                on_select=UnsyncCallback::new(move |value| selected_session.set(Some(value)))
                                on_archive=on_archive_session
                                on_pin=on_pin_session
                                on_rename=on_rename_session
                            />
                        }
                    }
                />
            </ul>
        </aside>
    }
}
