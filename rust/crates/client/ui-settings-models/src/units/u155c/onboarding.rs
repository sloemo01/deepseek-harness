//! Native shell-owned official DeepSeek onboarding overlay.
//!
//! The oracle's web automatic onboarding registration is deliberately not the
//! owner here: the GPUI shell mounts this overlay directly while reusing the
//! exact credential-only provider editor and the same joined Models snapshot.

use std::{rc::Rc, sync::Arc};

use dsh_prelude::futures::{StreamExt, channel::mpsc};
use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        Context, Entity, EventEmitter, Render, Subscription as GpuiSubscription, Task, Window,
        prelude::*, px,
    },
};

use super::{
    ModelsSettingsState, ModelsSettingsStore, ModelsStatus, ModelsWriteHost,
    NativeSettingsSchemaOperations, OnboardingReadiness, ProviderProfileEditor,
    ProviderProfileEditorEvent, ProviderProfileEditorOptions, SettingsSchemaOperations,
    onboarding_readiness,
};
use crate::units::{
    u150a::ModelListHost,
    u155b::{ModelsCopy, onboarding_modal},
};

/// Emitted after the step reaches a terminal completion decision.
pub struct NativeDeepSeekOnboardingComplete;

/// Shell-mounted first-run credential step. `automatic` is captured once, matching
/// the oracle; explicit openings bypass the provider-ready short circuit.

pub struct NativeDeepSeekOnboarding {
    store: Arc<ModelsSettingsStore>,
    schema: Arc<dyn SettingsSchemaOperations>,
    write: Arc<dyn ModelsWriteHost>,
    model_host: Rc<dyn ModelListHost>,
    automatic: bool,
    explicit: bool,
    finished: bool,
    editor: Option<Entity<ProviderProfileEditor>>,
    _store_subscription: super::Subscription,
    _updates: Task<()>,
    _editor_subscription: Option<GpuiSubscription>,
}

impl EventEmitter<NativeDeepSeekOnboardingComplete> for NativeDeepSeekOnboarding {}

impl NativeDeepSeekOnboarding {
    pub fn new(
        store: Arc<ModelsSettingsStore>,
        schema: Arc<dyn SettingsSchemaOperations>,
        write: Arc<dyn ModelsWriteHost>,
        model_host: Rc<dyn ModelListHost>,
        automatic: bool,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel(16);
        let sender = std::sync::Mutex::new(tx);
        let subscription = store.subscribe(Arc::new(move || {
            let _ = sender.lock().unwrap().try_send(());
        }));
        let updates = cx.spawn_in(window, async move |view, cx| {
            while rx.next().await.is_some() {
                if cx
                    .update(|window, cx| {
                        view.update(cx, |view, cx| {
                            view.sync(window, cx);
                            cx.notify();
                        })
                    })
                    .ok()
                    .and_then(Result::ok)
                    .is_none()
                {
                    break;
                }
            }
        });
        let mut this = Self {
            store,
            schema,
            write,
            model_host,
            automatic,
            explicit,
            finished: false,
            editor: None,
            _store_subscription: subscription,
            _updates: updates,
            _editor_subscription: None,
        };
        this.sync(window, cx);
        this
    }

    pub fn with_native_schema(
        store: Arc<ModelsSettingsStore>,
        write: Arc<dyn ModelsWriteHost>,
        model_host: Rc<dyn ModelListHost>,
        automatic: bool,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(
            store,
            Arc::new(NativeSettingsSchemaOperations::default()),
            write,
            model_host,
            automatic,
            explicit,
            window,
            cx,
        )
    }

    pub fn visible(&self) -> bool {
        !self.finished && self.editor.is_some()
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.editor = None;
        self._editor_subscription = None;
        cx.emit(NativeDeepSeekOnboardingComplete);
        cx.notify();
    }

    fn refresh(&self, cx: &mut Context<Self>) {
        if let Some(load) = self.store.refresh_if_loaded() {
            cx.spawn(async move |_, _| {
                load.refresh.await;
            })
            .detach();
        }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        if !self.automatic && !self.explicit {
            self.finish(cx);
            return;
        }
        let state = self.store.snapshot();
        if state.status == ModelsStatus::Idle {
            let load = self.store.load();
            cx.spawn(async move |_, _| {
                load.refresh.await;
            })
            .detach();
            return;
        }
        let readiness = onboarding_readiness(&state);
        match readiness {
            OnboardingReadiness::Loading => {}
            OnboardingReadiness::AdapterAbsent | OnboardingReadiness::Unavailable(_) => {
                self.finish(cx);
                return;
            }
            OnboardingReadiness::ProviderReady if !self.explicit => {
                self.finish(cx);
                return;
            }
            OnboardingReadiness::ProviderReady | OnboardingReadiness::CredentialMissing => {}
        }
        if self.editor.is_some() {
            return;
        }
        let Some((row, namespace)) = official_target(&state) else {
            return;
        };
        let route = row.entry.declaration.clone();
        let editor = cx.new(|cx| {
            ProviderProfileEditor::new(
                ProviderProfileEditorOptions {
                    provider: route.provider.clone(),
                    display_name: route.display_name.clone(),
                    declared: route.declared,
                    namespace,
                    settings_path: route.settings_path.clone(),
                    default_base_url: route.default_base_url.clone(),
                    base_url_env: route.base_url_env.clone().unwrap_or_default(),
                    native_auth: route.native_auth.clone(),
                    credential: row.credential.clone(),
                    credential_checks: row.credential_checks.clone().unwrap_or_default(),
                    read_only: false,
                    credential_only: true,
                    credential_required: true,
                    auto_focus_credential: true,
                    cancel_label_key: Some("onboardingLater"),
                    submit_label_key: Some("onboardingSave"),
                    submit_busy_label_key: Some("onboardingSaving"),
                },
                self.schema.clone(),
                self.write.clone(),
                self.model_host.clone(),
                window,
                cx,
            )
        });
        let subscription = cx.subscribe(&editor, |view, _, event, cx| match event {
            ProviderProfileEditorEvent::Close(false) => view.finish(cx),
            ProviderProfileEditorEvent::Close(true) => view.refresh(cx),
            ProviderProfileEditorEvent::Busy(_) => {}
        });
        self.editor = Some(editor);
        self._editor_subscription = Some(subscription);
        cx.notify();
    }
}

fn official_target(
    state: &ModelsSettingsState,
) -> Option<(super::ProviderRow, super::SettingsNamespaceView)> {
    let row = state.rows.iter().find(|row| {
        let route = &row.entry.declaration;
        route.provider == "deepseek-official"
            && route.settings_ns == "llm-deepseek"
            && route.settings_path.is_empty()
    })?;
    let namespace = state.namespaces.get("llm-deepseek")?.clone();
    Some((row.clone(), namespace))
}

impl Render for NativeDeepSeekOnboarding {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        if !self.visible() {
            return div();
        }
        let copy = ModelsCopy::current(cx);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(24.))
                    .text_color(cx.theme().palette.alias_label_secondary)
                    .child(copy.text("onboardingDescription")),
            )
            .child(self.editor.clone().expect("visible editor"));
        div().child(onboarding_modal(
            copy.text("onboardingTitle"),
            None,
            body,
            window,
            cx,
        ))
    }
}
