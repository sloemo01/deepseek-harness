//! Desktop welcome presentation; account and credential operations stay shell-owned.
//!
//! The DOM-independent state machine is exact: page navigation, sign-in attempt
//! projection, API-key validation, cancellation/copy revision checks, busy
//! suppression, analytics hooks, and the 2 second copy-feedback reset match
//! `WelcomePage.tsx`. Rendering is native GPUI and uses the oracle's dimensions,
//! copy, asset, focus order, hidden-page structure, and platform colors.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::gpui::{
    App, AssetSource, ClickEvent, Context, CursorStyle, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, MouseButton, Render, Result as GpuiResult, SharedString, Timer, Window, div,
    prelude::*, px, svg,
};
use dsh_ui_prelude::{ActiveTheme, DshAssets, FocusRing};

pub const WELCOME_BRAND_ASSET: &str = "apps/desktop/welcome-brand.svg";
pub const WELCOME_BRAND_SVG: &str = include_str!("assets/welcome-brand.svg");

/// Asset source facade adding only Welcome's byte-for-byte oracle artwork.
#[derive(Default)]
pub struct WelcomeAssets {
    base: DshAssets,
}

impl WelcomeAssets {
    pub fn new() -> Self {
        Self {
            base: DshAssets::new(),
        }
    }
}

impl AssetSource for WelcomeAssets {
    fn load(&self, path: &str) -> GpuiResult<Option<Cow<'static, [u8]>>> {
        if path == WELCOME_BRAND_ASSET {
            return Ok(Some(Cow::Borrowed(WELCOME_BRAND_SVG.as_bytes())));
        }
        self.base.load(path)
    }

    fn list(&self, path: &str) -> GpuiResult<Vec<SharedString>> {
        let mut assets = self.base.list(path)?;
        if WELCOME_BRAND_ASSET.starts_with(path) {
            assets.push(WELCOME_BRAND_ASSET.into());
        }
        Ok(assets)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WelcomePage {
    Entry,
    Key,
    Account,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum SignInPhase {
    Initializing,
    WaitingBrowser,
    Exchanging,
    Committing,
    Succeeded,
    Cancelled,
    Expired,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignInAttemptView {
    pub id: String,
    pub phase: SignInPhase,
    pub authorize_url: Option<String>,
    pub expires_at: Option<u64>,
    pub error_code: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountView {
    pub status: String,
    pub attempt: Option<SignInAttemptView>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CopyState {
    #[default]
    Idle,
    Busy,
    Copied,
    Failed,
}

/// Welcome localized copy, projected from the desktop locale owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WelcomeMessages {
    pub welcome_title: String,
    pub welcome_brand: String,
    pub welcome_tagline_before: String,
    pub welcome_tagline_brand: String,
    pub welcome_tagline_after: String,
    pub welcome_description: String,
    pub welcome_auth_starting: String,
    pub welcome_auth_waiting: String,
    pub welcome_auth_waiting_description: String,
    pub welcome_auth_exchanging: String,
    pub welcome_auth_expired: String,
    pub welcome_auth_expired_description: String,
    pub welcome_auth_failed: String,
    pub welcome_auth_copy_link: String,
    pub welcome_auth_copied: String,
    pub welcome_auth_copy_failed: String,
    pub welcome_auth_cancel: String,
    pub welcome_auth_retry: String,
    pub welcome_sign_in: String,
    pub welcome_api_key: String,
    pub welcome_key_title: String,
    pub welcome_key_description: String,
    pub welcome_key_placeholder: String,
    pub welcome_key_save: String,
    pub welcome_key_later: String,
    pub welcome_key_back: String,
    pub welcome_session_expired: String,
    pub welcome_key_blank: String,
    pub welcome_key_invalid: String,
    pub welcome_key_failed: String,
    pub welcome_continue_failed: String,
}

impl WelcomeMessages {
    pub fn english() -> Self {
        Self {
            welcome_title: "DeepSeek Harness".into(),
            welcome_brand: "DeepSeek Harness".into(),
            welcome_tagline_before: "Welcome to ".into(),
            welcome_tagline_brand: "DeepSeek Harness".into(),
            welcome_tagline_after: "".into(),
            welcome_description: "Build potential. Explore intelligence.".into(),
            welcome_auth_starting: "Opening sign in…".into(),
            welcome_auth_waiting: "Browser didn’t open automatically?".into(),
            welcome_auth_waiting_description: "Copy the sign-in link and open it in your browser to sign in.".into(),
            welcome_auth_exchanging: "Completing sign in…".into(),
            welcome_auth_expired: "Sign in timed out".into(),
            welcome_auth_expired_description: "Sign in again to continue".into(),
            welcome_auth_failed: "Could not complete sign in. Please try again.".into(),
            welcome_auth_copy_link: "Copy sign-in link".into(),
            welcome_auth_copied: "Copied".into(),
            welcome_auth_copy_failed: "Could not copy. Try again.".into(),
            welcome_auth_cancel: "Cancel".into(),
            welcome_auth_retry: "Sign in again".into(),
            welcome_sign_in: "Sign in".into(),
            welcome_api_key: "Add API Key".into(),
            welcome_key_title: "Add an API key to get started".into(),
            welcome_key_description: "Configure official DeepSeek models to start using Harness".into(),
            welcome_key_placeholder: "Enter API key".into(),
            welcome_key_save: "Save and continue".into(),
            welcome_key_later: "Set up later".into(),
            welcome_key_back: "Back to sign in".into(),
            welcome_session_expired: "You have signed out of your account, please log in again.".into(),
            welcome_key_blank: "Enter an API key.".into(),
            welcome_key_invalid: "Enter the API key itself, without quotes, spaces, or an environment-variable assignment.".into(),
            welcome_key_failed: "Could not save the API key. Please try again.".into(),
            welcome_continue_failed: "Could not open the workspace. Please try again.".into(),
        }
    }

    pub fn simplified_chinese() -> Self {
        let mut messages = Self::english();
        messages.welcome_tagline_before = "欢迎使用 ".into();
        messages.welcome_description = "组装无限可能，共探智能上限".into();
        messages.welcome_auth_starting = "正在打开登录…".into();
        messages.welcome_auth_waiting = "没有自动打开浏览器？".into();
        messages.welcome_auth_waiting_description = "复制登录链接，用浏览器手动打开完成登录".into();
        messages.welcome_auth_exchanging = "正在完成登录…".into();
        messages.welcome_auth_expired = "登录已超时".into();
        messages.welcome_auth_expired_description = "请重新登录后继续操作".into();
        messages.welcome_auth_failed = "登录未完成，请重试。".into();
        messages.welcome_auth_copy_link = "复制登录链接".into();
        messages.welcome_auth_copied = "已复制".into();
        messages.welcome_auth_copy_failed = "复制失败，请重试".into();
        messages.welcome_auth_cancel = "取消".into();
        messages.welcome_auth_retry = "重新登录".into();
        messages.welcome_sign_in = "登录".into();
        messages.welcome_api_key = "添加 API Key".into();
        messages.welcome_key_title = "添加一个 API Key 开始使用".into();
        messages.welcome_key_description = "配置 DeepSeek 官方模型，即可开始使用".into();
        messages.welcome_key_placeholder = "输入 API 密钥".into();
        messages.welcome_key_save = "保存并继续".into();
        messages.welcome_key_later = "稍后配置".into();
        messages.welcome_key_back = "返回登录".into();
        messages.welcome_session_expired = "登录信息已失效，请重新登录".into();
        messages.welcome_key_blank = "请输入 API 密钥。".into();
        messages.welcome_key_invalid =
            "请仅输入 API 密钥，不要包含引号、空格或环境变量赋值。".into();
        messages.welcome_key_failed = "无法保存 API 密钥，请重试。".into();
        messages.welcome_continue_failed = "无法打开工作区，请重试。".into();
        messages
    }

    pub fn japanese() -> Self {
        let mut messages = Self::english();
        messages.welcome_tagline_before = "ようこそ ".into();
        messages.welcome_description = "可能性を築く。知能を探求する。".into();
        messages.welcome_auth_starting = "ログインを開いています…".into();
        messages.welcome_auth_waiting = "ブラウザが自動で開きませんでしたか？".into();
        messages.welcome_auth_waiting_description =
            "ログインリンクをコピーしてブラウザで開き、ログインしてください。".into();
        messages.welcome_auth_exchanging = "ログインを完了しています…".into();
        messages.welcome_auth_expired = "ログインがタイムアウトしました".into();
        messages.welcome_auth_expired_description = "続行するには再度ログインしてください".into();
        messages.welcome_auth_failed =
            "ログインを完了できませんでした。もう一度お試しください。".into();
        messages.welcome_auth_copy_link = "ログインリンクをコピー".into();
        messages.welcome_auth_copied = "コピーしました".into();
        messages.welcome_auth_copy_failed =
            "コピーできませんでした。もう一度お試しください。".into();
        messages.welcome_auth_cancel = "キャンセル".into();
        messages.welcome_auth_retry = "再度ログイン".into();
        messages.welcome_sign_in = "ログイン".into();
        messages.welcome_api_key = "APIキーを追加".into();
        messages.welcome_key_title = "APIキーを追加して開始".into();
        messages.welcome_key_description =
            "公式のDeepSeekモデルを設定してHarnessを使い始めましょう".into();
        messages.welcome_key_placeholder = "APIキーを入力".into();
        messages.welcome_key_save = "保存して続行".into();
        messages.welcome_key_later = "後で設定".into();
        messages.welcome_key_back = "ログインに戻る".into();
        messages.welcome_session_expired =
            "アカウントからログアウトしました。再度ログインしてください。".into();
        messages.welcome_key_blank = "APIキーを入力してください。".into();
        messages.welcome_key_invalid =
            "引用符、スペース、環境変数の代入を含めず、APIキーそのものを入力してください。".into();
        messages.welcome_key_failed =
            "APIキーを保存できませんでした。もう一度お試しください。".into();
        messages.welcome_continue_failed =
            "ワークスペースを開けませんでした。もう一度お試しください。".into();
        messages
    }
}

/// Isolated shell operations used by Welcome. No credential reaches rendering.
#[async_trait]
pub trait WelcomeOperations: Send + Sync {
    async fn analytics(
        &self,
        _event_name: &str,
        _button_name: Option<&str>,
    ) -> dsh_prelude::anyhow::Result<()> {
        Ok(())
    }
    async fn take_notice(&self) -> dsh_prelude::anyhow::Result<Option<String>>;
    async fn start_sign_in(&self) -> dsh_prelude::anyhow::Result<AccountView>;
    async fn cancel_sign_in(&self, id: &str) -> dsh_prelude::anyhow::Result<AccountView>;
    async fn copy_sign_in_link(&self, id: &str) -> dsh_prelude::anyhow::Result<()>;
    async fn save_api_key(&self, value: &str) -> dsh_prelude::anyhow::Result<bool>;
    async fn skip(&self) -> dsh_prelude::anyhow::Result<()>;
}

/// Authentication facts supplied at cold start or after a completed sign-out.
pub struct WelcomeAuthentication {
    pub logged_in: bool,
    pub has_api_key: bool,
}

pub fn needs_welcome(authentication: &WelcomeAuthentication) -> bool {
    !authentication.logged_in && !authentication.has_api_key
}

/// Exact API-key lexical validation from the React page.
pub fn validate_api_key_draft(value: &str) -> Result<(), WelcomeKeyValidation> {
    if value.is_empty() {
        return Err(WelcomeKeyValidation::Blank);
    }
    let visible_ascii = value.bytes().all(|byte| (0x21..=0x7e).contains(&byte));
    let bytes = value.as_bytes();
    let mut assignment = bytes.first().is_some_and(|byte| byte.is_ascii_uppercase());
    if assignment {
        let mut index = 1;
        while index < bytes.len()
            && (bytes[index].is_ascii_uppercase()
                || bytes[index].is_ascii_digit()
                || bytes[index] == b'_')
        {
            index += 1;
        }
        assignment = index < bytes.len()
            && bytes[index] == b'='
            && bytes.get(index + 1).is_some_and(|next| *next != b'=');
    }
    let quoted = matches!(bytes.first(), Some(b'"' | b'\'' | b'`'))
        && bytes.first() == bytes.last()
        && bytes.len() > 1;
    if !visible_ascii || assignment || quoted {
        return Err(WelcomeKeyValidation::Invalid);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WelcomeKeyValidation {
    Blank,
    Invalid,
}

/// DOM-independent Welcome state. Public methods deliberately mirror the React
/// event handlers so GPUI and tests exercise one behavior implementation.
#[derive(Clone, Debug)]
pub struct WelcomeModel {
    pub expiry_notice: bool,
    pub page: WelcomePage,
    pub attempt: Option<SignInAttemptView>,
    pub starting: bool,
    pub cancelling: bool,
    pub copy_state: CopyState,
    pub draft: String,
    pub error: String,
    pub busy: bool,
    pub revision: u64,
    pub focus_entry: bool,
}

impl Default for WelcomeModel {
    fn default() -> Self {
        Self {
            expiry_notice: false,
            page: WelcomePage::Entry,
            attempt: None,
            starting: false,
            cancelling: false,
            copy_state: CopyState::Idle,
            draft: String::new(),
            error: String::new(),
            busy: false,
            revision: 0,
            focus_entry: false,
        }
    }
}

impl WelcomeModel {
    pub fn navigate(&mut self, next: WelcomePage) {
        self.page = next;
    }

    /// Account-state publication behavior, including suppression while editing
    /// the API-key page and cancellation returning to the initial choices.
    pub fn show_account(&mut self, state: &AccountView) -> bool {
        if self.page == WelcomePage::Key
            || (state.attempt.is_none() && self.page == WelcomePage::Entry)
        {
            return false;
        }
        self.attempt = state.attempt.clone();
        self.starting = false;
        self.copy_state = CopyState::Idle;
        self.page = if state.attempt.is_none()
            || state
                .attempt
                .as_ref()
                .is_some_and(|attempt| attempt.phase == SignInPhase::Cancelled)
        {
            WelcomePage::Entry
        } else {
            WelcomePage::Account
        };
        true
    }

    pub fn phase(&self) -> SignInPhase {
        if self.starting {
            SignInPhase::Initializing
        } else {
            self.attempt
                .as_ref()
                .map_or(SignInPhase::Failed, |attempt| attempt.phase)
        }
    }

    pub fn waiting(&self) -> bool {
        self.phase() == SignInPhase::WaitingBrowser
    }

    pub fn failed(&self) -> bool {
        matches!(self.phase(), SignInPhase::Expired | SignInPhase::Failed)
    }

    pub fn title<'a>(&self, messages: &'a WelcomeMessages) -> &'a str {
        match self.phase() {
            SignInPhase::Initializing => &messages.welcome_auth_starting,
            SignInPhase::WaitingBrowser => &messages.welcome_auth_waiting,
            SignInPhase::Expired => &messages.welcome_auth_expired,
            SignInPhase::Failed => &messages.welcome_auth_failed,
            _ => &messages.welcome_auth_exchanging,
        }
    }

    pub fn cancel_disabled(&self) -> bool {
        let phase = self.phase();
        self.cancelling
            || matches!(phase, SignInPhase::Committing | SignInPhase::Succeeded)
            || (phase == SignInPhase::Initializing && self.attempt.is_none())
    }

    pub fn back_to_entry(&mut self) {
        if self.busy {
            return;
        }
        self.draft.clear();
        self.error.clear();
        self.focus_entry = true;
        self.navigate(WelcomePage::Entry);
    }

    pub fn validate_key(&self, messages: &WelcomeMessages) -> Result<String, String> {
        let value = self.draft.trim().to_owned();
        match validate_api_key_draft(&value) {
            Ok(()) => Ok(value),
            Err(WelcomeKeyValidation::Blank) => Err(messages.welcome_key_blank.clone()),
            Err(WelcomeKeyValidation::Invalid) => Err(messages.welcome_key_invalid.clone()),
        }
    }
}

/// Native GPUI Welcome window content.
pub struct WelcomeView {
    operations: Arc<dyn WelcomeOperations>,
    messages: WelcomeMessages,
    model: WelcomeModel,
    key_focus: FocusHandle,
    entry_key_focus: FocusHandle,
}

impl WelcomeView {
    pub fn new(
        operations: Arc<dyn WelcomeOperations>,
        messages: WelcomeMessages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key_focus = cx.focus_handle().tab_index(1).tab_stop(true);
        let entry_key_focus = cx.focus_handle().tab_index(2).tab_stop(true);
        window.focus(&key_focus);
        let view = Self {
            operations,
            messages,
            model: WelcomeModel::default(),
            key_focus,
            entry_key_focus,
        };
        view.take_notice(cx);
        view
    }

    pub fn model(&self) -> &WelcomeModel {
        &self.model
    }

    pub fn handle_account_state(&mut self, state: &AccountView, cx: &mut Context<Self>) {
        self.model.revision += 1;
        self.take_notice(cx);
        self.model.show_account(state);
        cx.notify();
    }

    fn take_notice(&self, cx: &mut Context<Self>) {
        let operations = Arc::clone(&self.operations);
        cx.spawn(async move |view, cx| {
            if let Ok(Some(notice)) = operations.take_notice().await {
                if notice == "session-expired" {
                    let _ = view.update(cx, |this, cx| {
                        this.model.expiry_notice = true;
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn analytics(&self, event: &'static str, button: Option<&'static str>, cx: &mut Context<Self>) {
        let operations = Arc::clone(&self.operations);
        cx.spawn(async move |_, _| {
            let _ = operations.analytics(event, button).await;
        })
        .detach();
    }

    pub fn navigate_key(&mut self, analytics: bool, cx: &mut Context<Self>) {
        if analytics {
            self.analytics("auth_page_click", Some("api-key"), cx);
        }
        self.model.navigate(WelcomePage::Key);
        cx.notify();
    }

    pub fn start_sign_in(&mut self, analytics: bool, cx: &mut Context<Self>) {
        if analytics {
            self.analytics("auth_page_click", Some("sign_in"), cx);
        }
        self.model.navigate(WelcomePage::Account);
        self.model.starting = true;
        self.model.attempt = None;
        self.model.revision += 1;
        let revision = self.model.revision;
        let operations = Arc::clone(&self.operations);
        cx.spawn(async move |view, cx| {
            let result = operations.start_sign_in().await;
            let _ = view.update(cx, |this, cx| {
                if this.model.revision == revision {
                    if let Ok(state) = result {
                        this.model.show_account(&state);
                    } else {
                        this.model.starting = false;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.model.cancelling || self.model.attempt.is_none() {
            return;
        }
        self.model.cancelling = true;
        self.model.revision += 1;
        let revision = self.model.revision;
        let id = self.model.attempt.as_ref().expect("checked").id.clone();
        let operations = Arc::clone(&self.operations);
        cx.spawn(async move |view, cx| {
            let state = operations.cancel_sign_in(&id).await.ok();
            let _ = view.update(cx, |this, cx| {
                this.model.cancelling = false;
                if this.model.revision == revision {
                    if let Some(state) = state {
                        this.model.show_account(&state);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn copy_link(&mut self, cx: &mut Context<Self>) {
        let Some(attempt) = self.model.attempt.clone() else {
            return;
        };
        if attempt.phase != SignInPhase::WaitingBrowser
            || matches!(self.model.copy_state, CopyState::Busy | CopyState::Copied)
        {
            return;
        }
        self.model.copy_state = CopyState::Busy;
        let operations = Arc::clone(&self.operations);
        let expected = attempt.id.clone();
        cx.spawn(async move |view, cx| {
            let result = operations.copy_sign_in_link(&attempt.id).await;
            let _ = view.update(cx, |this, cx| {
                if this
                    .model
                    .attempt
                    .as_ref()
                    .is_some_and(|current| current.id == expected)
                {
                    this.model.copy_state = if result.is_ok() {
                        CopyState::Copied
                    } else {
                        CopyState::Failed
                    };
                    cx.notify();
                    if matches!(this.model.copy_state, CopyState::Copied | CopyState::Failed) {
                        cx.spawn(async move |view, cx| {
                            Timer::after(Duration::from_secs(2)).await;
                            let _ = view.update(cx, |this, cx| {
                                if matches!(
                                    this.model.copy_state,
                                    CopyState::Copied | CopyState::Failed
                                ) {
                                    this.model.copy_state = CopyState::Idle;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.busy {
            return;
        }
        self.analytics("api_key_save_click", None, cx);
        let value = match self.model.validate_key(&self.messages) {
            Ok(value) => value,
            Err(error) => {
                self.model.error = error;
                window.focus(&self.key_focus);
                cx.notify();
                return;
            }
        };
        self.model.busy = true;
        self.model.error.clear();
        let operations = Arc::clone(&self.operations);
        cx.spawn(async move |view, cx| {
            let result = operations.save_api_key(&value).await;
            let _ = view.update(cx, |this, cx| {
                match result {
                    Ok(true) => this.model.draft.clear(),
                    _ => this.model.error = this.messages.welcome_key_failed.clone(),
                }
                this.model.busy = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn skip(&mut self, cx: &mut Context<Self>) {
        if self.model.busy {
            return;
        }
        self.model.busy = true;
        let operations = Arc::clone(&self.operations);
        cx.spawn(async move |view, cx| {
            let result = operations.skip().await;
            let _ = view.update(cx, |this, cx| {
                if result.is_ok() {
                    this.model.draft.clear();
                } else {
                    this.model.error = this.messages.welcome_continue_failed.clone();
                }
                this.model.busy = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "enter" => {
                if !self.model.draft.trim().is_empty() {
                    self.save_key(window, cx);
                }
            }
            "backspace" => {
                self.model.draft.pop();
                self.model.error.clear();
            }
            "tab" | "escape" => return,
            _ => {
                if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                    return;
                }
                if let Some(text) = &event.keystroke.key_char {
                    self.model.draft.push_str(text);
                    self.model.error.clear();
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn button(
        id: &'static str,
        label: impl Into<SharedString>,
        primary: bool,
        disabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        let mut button = div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .h(px(44.))
            .px(px(16.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .line_height(px(22.))
            .cursor_pointer()
            .child(label.into());
        if primary {
            button = button
                .bg(palette.alias_label_primary)
                .text_color(palette.alias_label_primary_inverted)
                .border_color(palette.alias_label_primary)
                .hover(move |style| style.bg(palette.alias_button_primary_hover));
        } else {
            button = button
                .bg(palette.alias_button_elevated_fill)
                .text_color(palette.alias_label_primary)
                .border_color(palette.alias_border_l2)
                .hover(move |style| style.bg(palette.alias_button_floating_hover));
        }
        if disabled {
            button = button.opacity(0.4).cursor(CursorStyle::Arrow);
        } else {
            button = button.on_click(cx.listener(on_click));
        }
        button
    }

    fn auth_loading(cx: &mut Context<Self>) -> impl IntoElement {
        let color = cx.theme().palette.alias_label_primary_inverted;
        div()
            .id("auth-loading")
            .flex()
            .items_center()
            .justify_center()
            .h(px(44.))
            .w_full()
            .rounded(px(10.))
            .bg(cx.theme().palette.alias_label_primary)
            .child(
                div()
                    .size(px(16.))
                    .rounded_full()
                    .border_2()
                    .border_color(color)
                    .border_t_0()
                    .opacity(0.9),
            )
    }
}

impl Focusable for WelcomeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        if self.model.page == WelcomePage::Key {
            self.key_focus.clone()
        } else {
            self.entry_key_focus.clone()
        }
    }
}

impl Render for WelcomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let messages = &self.messages;
        let model = &self.model;
        let failed = model.failed();
        let waiting = model.waiting();
        let expired = model.phase() == SignInPhase::Expired;

        let mut content = div()
            .id("welcome")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .px(px(48.))
            .pt(px(24.))
            .pb(px(76.))
            .child(svg().path(WELCOME_BRAND_ASSET).w_full().h(px(40.)))
            .child(div().flex_1());

        if model.page == WelcomePage::Entry {
            content = content.child(
                div()
                    .id("tagline")
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_size(px(24.))
                    .line_height(px(40.))
                    .font_weight(FontWeight::LIGHT)
                    .text_color(palette.alias_label_secondary)
                    .child(
                        div()
                            .id("welcome-heading")
                            .flex()
                            .child(messages.welcome_tagline_before.clone())
                            .child(
                                div()
                                    .text_color(palette.alias_label_primary)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(26.))
                                    .child(messages.welcome_tagline_brand.clone()),
                            )
                            .child(messages.welcome_tagline_after.clone()),
                    )
                    .child(
                        div()
                            .id("welcome-description")
                            .child(messages.welcome_description.clone()),
                    ),
            );
        }

        if model.page == WelcomePage::Key {
            let masked = if self.model.draft.is_empty() {
                messages.welcome_key_placeholder.clone()
            } else {
                "•".repeat(self.model.draft.chars().count())
            };
            content = content.child(
                div()
                    .id("key-form")
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(40.))
                    .w(px(440.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("key-title")
                                    .text_size(px(20.))
                                    .line_height(px(32.))
                                    .child(messages.welcome_key_title.clone()),
                            )
                            .child(
                                div()
                                    .id("key-description")
                                    .text_size(px(16.))
                                    .line_height(px(22.))
                                    .text_color(palette.alias_label_secondary)
                                    .child(messages.welcome_key_description.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id("key-field")
                            .w_full()
                            .track_focus(&self.key_focus)
                            .focus_ring_inset(cx)
                            .cursor(CursorStyle::IBeam)
                            .h(px(48.))
                            .px(px(14.))
                            .py(px(7.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(if self.model.error.is_empty() {
                                palette.alias_border_l4
                            } else {
                                palette.alias_label_primary
                            })
                            .text_size(px(14.))
                            .line_height(px(24.))
                            .text_color(if self.model.draft.is_empty() {
                                palette.alias_label_caption
                            } else {
                                palette.alias_label_primary
                            })
                            .on_key_down(cx.listener(Self::key_down))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    window.focus(&this.key_focus);
                                    cx.notify();
                                }),
                            )
                            .child(masked),
                    )
                    .when(!self.model.error.is_empty(), |parent| {
                        parent.child(
                            div()
                                .id("key-error")
                                .pt(px(8.))
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(palette.alias_label_primary)
                                .child(self.model.error.clone()),
                        )
                    }),
            );
        }

        if model.page == WelcomePage::Account {
            let copy_label = match model.copy_state {
                CopyState::Copied => messages.welcome_auth_copied.clone(),
                CopyState::Failed => messages.welcome_auth_copy_failed.clone(),
                _ => messages.welcome_auth_copy_link.clone(),
            };
            content = content.child(
                div()
                    .id("auth-page")
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(if waiting || expired { 12. } else { 8. }))
                    .pt(px(if waiting || expired { 28. } else { 0. }))
                    .child(
                        div()
                            .id("auth-status")
                            .text_size(px(20.))
                            .line_height(px(if waiting || expired { 24. } else { 32. }))
                            .child(model.title(messages).to_owned()),
                    )
                    .when(waiting || expired, |parent| {
                        parent.child(
                            div()
                                .id("auth-description")
                                .text_size(px(16.))
                                .line_height(px(if waiting || expired { 16. } else { 22. }))
                                .text_color(palette.alias_label_secondary)
                                .child(if waiting {
                                    messages.welcome_auth_waiting_description.clone()
                                } else {
                                    messages.welcome_auth_expired_description.clone()
                                }),
                        )
                    })
                    .when(waiting, |parent| {
                        parent.child(
                            div()
                                .id("auth-copy")
                                .mt(px(20.))
                                .w(px(240.))
                                .min_h(px(17.))
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .text_color(palette.alias_label_secondary)
                                .underline()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.copy_link(cx)))
                                .child(copy_label),
                        )
                    }),
            );
        }

        content = content.child(div().flex_1());

        let mut actions = div()
            .id(match model.page {
                WelcomePage::Entry => "entry-actions",
                WelcomePage::Key => "key-actions",
                WelcomePage::Account => "auth-actions",
            })
            .flex()
            .flex_col()
            .gap(px(16.))
            .w(px(240.))
            .h(px(104.));

        match model.page {
            WelcomePage::Entry => {
                actions = actions
                    .child(Self::button(
                        "sign-in",
                        messages.welcome_sign_in.clone(),
                        true,
                        false,
                        cx,
                        |this, _, _, cx| {
                            this.start_sign_in(true, cx);
                        },
                    ))
                    .child(
                        div()
                            .id("api-key")
                            .track_focus(&self.entry_key_focus)
                            .focus_ring_inset(cx)
                            .child(Self::button(
                                "api-key-inner",
                                messages.welcome_api_key.clone(),
                                false,
                                false,
                                cx,
                                |this, _, _, cx| {
                                    this.navigate_key(true, cx);
                                },
                            )),
                    );
            }
            WelcomePage::Key => {
                actions = actions
                    .child(Self::button(
                        "save-key",
                        messages.welcome_key_save.clone(),
                        true,
                        model.busy || model.draft.trim().is_empty(),
                        cx,
                        |this, _, window, cx| this.save_key(window, cx),
                    ))
                    .child(Self::button(
                        "skip-key",
                        messages.welcome_key_later.clone(),
                        false,
                        model.busy,
                        cx,
                        |this, _, _, cx| {
                            this.skip(cx);
                        },
                    ))
                    .child(
                        div()
                            .id("back-to-login")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(28.))
                            .mt(px(16.))
                            .rounded(px(24.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(if model.busy {
                                palette.alias_label_caption
                            } else {
                                palette.alias_label_secondary
                            })
                            .cursor_pointer()
                            .when(!model.busy, |element| {
                                element.on_click(cx.listener(|this, _, _, cx| {
                                    this.model.back_to_entry();
                                    cx.notify();
                                }))
                            })
                            .child(messages.welcome_key_back.clone()),
                    );
            }
            WelcomePage::Account => {
                if failed {
                    actions = actions
                        .child(Self::button(
                            "auth-retry",
                            messages.welcome_auth_retry.clone(),
                            true,
                            false,
                            cx,
                            |this, _, _, cx| {
                                this.start_sign_in(true, cx);
                            },
                        ))
                        .child(Self::button(
                            "auth-api-key",
                            messages.welcome_api_key.clone(),
                            false,
                            false,
                            cx,
                            |this, _, _, cx| {
                                this.navigate_key(true, cx);
                            },
                        ));
                } else {
                    actions = actions.child(Self::auth_loading(cx)).child(Self::button(
                        "auth-cancel",
                        messages.welcome_auth_cancel.clone(),
                        false,
                        model.cancel_disabled(),
                        cx,
                        |this, _, _, cx| this.cancel_sign_in(cx),
                    ));
                }
            }
        }
        content = content.child(actions);

        let mut root = div()
            .id("root")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(16.))
            .py(px(6.))
            .bg(dsh_ui_prelude::gpui::transparent_black())
            .text_color(palette.alias_label_primary)
            .font_family(cx.theme().typography.brand_family.clone())
            .font_weight(FontWeight::LIGHT)
            .child(div().id("titlebar").h(px(36.)).flex_none())
            .child(content);
        if model.expiry_notice {
            root = root.child(
                div()
                    .id("welcome-session-expired")
                    .absolute()
                    .top(px(44.))
                    .right(px(16.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(palette.alias_bg_layer_3)
                    .text_color(palette.alias_label_primary)
                    .text_size(px(13.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.model.expiry_notice = false;
                        cx.notify();
                    }))
                    .child(messages.welcome_session_expired.clone()),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_validation_matches_welcome_rules() {
        assert!(validate_api_key_draft("sk-abc_123").is_ok());
        assert_eq!(validate_api_key_draft(""), Err(WelcomeKeyValidation::Blank));
        assert_eq!(
            validate_api_key_draft("sk abc"),
            Err(WelcomeKeyValidation::Invalid)
        );
        assert_eq!(
            validate_api_key_draft("DEEPSEEK_KEY=abc"),
            Err(WelcomeKeyValidation::Invalid)
        );
        assert_eq!(
            validate_api_key_draft("\"abc\""),
            Err(WelcomeKeyValidation::Invalid)
        );
        assert!(validate_api_key_draft("DEEPSEEK_KEY==abc").is_ok());
    }

    #[test]
    fn account_state_controls_page_visibility() {
        let mut model = WelcomeModel::default();
        assert!(!model.show_account(&AccountView {
            status: "signed-out".into(),
            attempt: None
        }));
        model.navigate(WelcomePage::Key);
        assert!(!model.show_account(&AccountView {
            status: "signed-out".into(),
            attempt: Some(SignInAttemptView {
                id: "a".into(),
                phase: SignInPhase::WaitingBrowser,
                authorize_url: None,
                expires_at: None,
                error_code: None,
            }),
        }));
        model.navigate(WelcomePage::Account);
        assert!(model.show_account(&AccountView {
            status: "signed-out".into(),
            attempt: Some(SignInAttemptView {
                id: "a".into(),
                phase: SignInPhase::Cancelled,
                authorize_url: None,
                expires_at: None,
                error_code: None,
            }),
        }));
        assert_eq!(model.page, WelcomePage::Entry);
    }
}
