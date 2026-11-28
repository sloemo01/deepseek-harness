//! Web search and fetch settings page (`packages/client/ui-settings-web-search`).
//!
//! Manages provider selection (`web`), DeepSeek Search/Fetch API settings
//! (`web-deepseek-api`), and legacy Messages search settings + credential
//! reference (`web-search-deepseek`), registering into `plugins.item` at order 20.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{AnyElement, App, Div, FontWeight, Rgba, Window, prelude::*};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Locale, div, px};

pub const LOCALE_NAMESPACE: &str = "settings.webSearch";
pub const WEB_NS: &str = "web";
pub const WEB_API_NS: &str = "web-deepseek-api";
pub const WEB_SEARCH_NS: &str = "web-search-deepseek";
pub const SLOT: &str = "plugins.item";
pub const ENTRY_ID: &str = "web-search";
pub const ORDER: i32 = 20;

pub const PROVIDER_API_SEARCH: &str = "deepseek-search-api";
pub const PROVIDER_LEGACY_SEARCH: &str = "deepseek-official";
pub const PROVIDER_LOCAL_FETCH: &str = "http";
pub const PROVIDER_API_FETCH: &str = "deepseek-fetch-api";
pub const DEFAULT_API_KEY_REF: &str = "DEEPSEEK_API_KEY";
pub const AUTO_ID: &str = "";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebBilling {
    #[default]
    Auto,
    Account,
    ApiKey,
}

impl WebBilling {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Account => "account",
            Self::ApiKey => "api-key",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "account" => Some(Self::Account),
            "api-key" => Some(Self::ApiKey),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    Search,
    Fetch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebSearchKind {
    DeepSeek,
    Legacy,
    Plugin,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebFetchKind {
    Local,
    DeepSeek,
    Plugin,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WebSearchField {
    Count,
    MessagesBaseUrl,
    MaxUses,
    LegacyApiKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebProviderInfo {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderList {
    pub search: Vec<WebProviderInfo>,
    pub fetch: Vec<WebProviderInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebProviderOption {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub missing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBillingState {
    pub value: WebBilling,
    pub overridden: bool,
    pub advanced_override: Vec<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldState {
    pub text: String,
    pub overridden: bool,
    pub invalid: bool,
    pub dirty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebApiKeyState {
    pub text: String,
    pub configured: bool,
    pub writable: bool,
    pub ref_name: String,
    pub dirty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebProviderSectionState<K> {
    pub selected: String,
    pub options: Vec<WebProviderOption>,
    pub kind: K,
    pub auto: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebNamespaceSnapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub search_provider: Option<String>,
    pub base_search_provider: Option<String>,
    pub fetch_provider: Option<String>,
    pub base_fetch_provider: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebApiSnapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub count: Option<i64>,
    pub base_count: Option<i64>,
    pub count_overridden: bool,
    pub search_billing: Option<WebBilling>,
    pub base_search_billing: Option<WebBilling>,
    pub search_billing_overridden: bool,
    pub fetch_billing: Option<WebBilling>,
    pub base_fetch_billing: Option<WebBilling>,
    pub fetch_billing_overridden: bool,
    pub search_base_url: Option<String>,
    pub search_api_key_env: Option<String>,
    pub fetch_base_url: Option<String>,
    pub fetch_api_key_env: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebLegacySnapshot {
    pub availability: Availability,
    pub writable: bool,
    pub revision: Option<u64>,
    pub api_key_env: Option<String>,
    pub base_url: Option<String>,
    pub base_base_url: Option<String>,
    pub base_url_overridden: bool,
    pub max_uses: Option<i64>,
    pub base_max_uses: Option<i64>,
    pub max_uses_overridden: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialStatus {
    pub configured: bool,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSearchCardState {
    pub available: bool,
    pub writable: bool,
    pub dirty: bool,
    pub invalid: bool,
    pub saving: bool,
    pub failed: bool,
    pub selection_blocked: bool,
    pub providers_failed: bool,
    pub search: WebProviderSectionState<WebSearchKind>,
    pub fetch: WebProviderSectionState<WebFetchKind>,
    pub count: FieldState,
    pub search_billing: Option<WebBillingState>,
    pub fetch_billing: Option<WebBillingState>,
    pub legacy_key: Option<WebApiKeyState>,
    pub messages_base_url: FieldState,
    pub max_uses: FieldState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveMutation {
    SetProvider {
        capability: Capability,
        provider: Option<String>,
        expected_revision: Option<u64>,
    },
    SetCount {
        value: Option<i64>,
        expected_revision: Option<u64>,
    },
    SetBilling {
        capability: Capability,
        billing: Option<WebBilling>,
        expected_revision: Option<u64>,
    },
    SetLegacyBaseUrl {
        value: Option<String>,
        expected_revision: Option<u64>,
    },
    SetLegacyMaxUses {
        value: Option<i64>,
        expected_revision: Option<u64>,
    },
    WriteCredential {
        ref_name: String,
        secret: String,
    },
}

fn order_options(
    providers: &[WebProviderInfo],
    official: &[&str],
    selected: &str,
) -> Vec<WebProviderOption> {
    let mut out = Vec::new();
    for id in official {
        if let Some(info) = providers.iter().find(|p| p.id == *id) {
            out.push(WebProviderOption {
                id: info.id.clone(),
                title: info.title.clone(),
                description: info.description.clone(),
                missing: false,
            });
        }
    }
    for info in providers {
        if !official.contains(&info.id.as_str()) {
            out.push(WebProviderOption {
                id: info.id.clone(),
                title: info.title.clone(),
                description: info.description.clone(),
                missing: false,
            });
        }
    }
    if !selected.is_empty() && !out.iter().any(|o| o.id == selected) {
        out.push(WebProviderOption {
            id: selected.to_string(),
            title: None,
            description: None,
            missing: true,
        });
    }
    out
}

fn parse_positive_int(text: &str) -> Result<Option<i64>, ()> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let val: i64 = trimmed.parse().map_err(|_| ())?;
    if val >= 1 { Ok(Some(val)) } else { Err(()) }
}

#[derive(Default)]
pub struct WebSearchCardController {
    web: WebNamespaceSnapshot,
    api: WebApiSnapshot,
    legacy: WebLegacySnapshot,
    providers: ProviderList,
    providers_failed: bool,
    credential: CredentialStatus,

    draft_search_provider: Option<String>,
    draft_fetch_provider: Option<String>,
    draft_count: Option<(String, bool)>,
    draft_search_billing: Option<WebBilling>,
    draft_fetch_billing: Option<WebBilling>,
    draft_base_url: Option<(String, bool)>,
    draft_max_uses: Option<(String, bool)>,
    draft_api_key: Option<(String, String)>, // (ref_name, text)

    saving: bool,
    failed: bool,
}

impl WebSearchCardController {
    pub fn new(web: WebNamespaceSnapshot, api: WebApiSnapshot, legacy: WebLegacySnapshot) -> Self {
        Self {
            web,
            api,
            legacy,
            ..Self::default()
        }
    }

    pub fn publish_web(&mut self, web: WebNamespaceSnapshot) {
        self.web = web;
    }

    pub fn publish_api(&mut self, api: WebApiSnapshot) {
        self.api = api;
    }

    pub fn publish_legacy(&mut self, legacy: WebLegacySnapshot) {
        let prev_ref = self.current_api_key_ref().to_string();
        self.legacy = legacy;
        if self.current_api_key_ref() != prev_ref {
            self.draft_api_key = None;
        }
    }

    pub fn publish_providers(&mut self, providers: ProviderList) {
        self.providers = providers;
        self.providers_failed = false;
    }

    pub fn set_providers_failed(&mut self, failed: bool) {
        self.providers_failed = failed;
    }

    pub fn publish_credential(&mut self, status: CredentialStatus) {
        self.credential = status;
    }

    fn current_api_key_ref(&self) -> &str {
        self.legacy
            .api_key_env
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_API_KEY_REF)
    }

    pub fn select_provider(&mut self, capability: Capability, provider_id: String) {
        if self.saving || !self.web.writable {
            return;
        }
        match capability {
            Capability::Search => self.draft_search_provider = Some(provider_id),
            Capability::Fetch => self.draft_fetch_provider = Some(provider_id),
        }
        self.failed = false;
    }

    pub fn select_billing(&mut self, capability: Capability, billing: WebBilling) {
        if self.saving || !self.api.writable {
            return;
        }
        match capability {
            Capability::Search => self.draft_search_billing = Some(billing),
            Capability::Fetch => self.draft_fetch_billing = Some(billing),
        }
        self.failed = false;
    }

    pub fn edit(&mut self, field: WebSearchField, text: String) {
        if self.saving {
            return;
        }
        match field {
            WebSearchField::Count => self.draft_count = Some((text, false)),
            WebSearchField::MessagesBaseUrl => self.draft_base_url = Some((text, false)),
            WebSearchField::MaxUses => self.draft_max_uses = Some((text, false)),
            WebSearchField::LegacyApiKey => {
                let ref_name = self.current_api_key_ref().to_string();
                self.draft_api_key = Some((ref_name, text));
            }
        }
        self.failed = false;
    }

    pub fn reset_field(&mut self, field: WebSearchField) {
        if self.saving {
            return;
        }
        match field {
            WebSearchField::Count => {
                let base = self
                    .api
                    .base_count
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                self.draft_count = Some((base, true));
            }
            WebSearchField::MessagesBaseUrl => {
                let base = self.legacy.base_base_url.clone().unwrap_or_default();
                self.draft_base_url = Some((base, true));
            }
            WebSearchField::MaxUses => {
                let base = self
                    .legacy
                    .base_max_uses
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                self.draft_max_uses = Some((base, true));
            }
            WebSearchField::LegacyApiKey => {
                self.draft_api_key = None;
            }
        }
        self.failed = false;
    }

    pub fn discard(&mut self) {
        if self.saving {
            return;
        }
        self.draft_search_provider = None;
        self.draft_fetch_provider = None;
        self.draft_count = None;
        self.draft_search_billing = None;
        self.draft_fetch_billing = None;
        self.draft_base_url = None;
        self.draft_max_uses = None;
        self.draft_api_key = None;
        self.failed = false;
    }

    pub fn state(&self) -> WebSearchCardState {
        let search_selected = self
            .draft_search_provider
            .as_deref()
            .or(self.web.search_provider.as_deref())
            .unwrap_or("")
            .to_string();
        let fetch_selected = self
            .draft_fetch_provider
            .as_deref()
            .or(self.web.fetch_provider.as_deref())
            .unwrap_or("")
            .to_string();

        let search_kind = match search_selected.as_str() {
            "" => WebSearchKind::None,
            PROVIDER_API_SEARCH => {
                if self.api.availability == Availability::Ready {
                    WebSearchKind::DeepSeek
                } else {
                    WebSearchKind::Plugin
                }
            }
            PROVIDER_LEGACY_SEARCH => {
                if self.legacy.availability == Availability::Ready {
                    WebSearchKind::Legacy
                } else {
                    WebSearchKind::Plugin
                }
            }
            _ => WebSearchKind::Plugin,
        };

        let fetch_kind = match fetch_selected.as_str() {
            "" => WebFetchKind::None,
            PROVIDER_LOCAL_FETCH => WebFetchKind::Local,
            PROVIDER_API_FETCH => {
                if self.api.availability == Availability::Ready {
                    WebFetchKind::DeepSeek
                } else {
                    WebFetchKind::Plugin
                }
            }
            _ => WebFetchKind::Plugin,
        };

        let search_options = order_options(
            &self.providers.search,
            &[PROVIDER_API_SEARCH, PROVIDER_LEGACY_SEARCH],
            &search_selected,
        );
        let fetch_options = order_options(
            &self.providers.fetch,
            &[PROVIDER_LOCAL_FETCH, PROVIDER_API_FETCH],
            &fetch_selected,
        );

        let count_state = match &self.draft_count {
            None => FieldState {
                text: self.api.count.map(|v| v.to_string()).unwrap_or_default(),
                overridden: self.api.count_overridden,
                invalid: false,
                dirty: false,
            },
            Some((text, clear)) => {
                let invalid = !*clear && parse_positive_int(text).is_err();
                let dirty = if *clear {
                    self.api.count_overridden
                } else {
                    *text != self.api.count.map(|v| v.to_string()).unwrap_or_default()
                };
                FieldState {
                    text: text.clone(),
                    overridden: !*clear && !text.trim().is_empty(),
                    invalid,
                    dirty,
                }
            }
        };

        let base_url_state = match &self.draft_base_url {
            None => FieldState {
                text: self.legacy.base_url.clone().unwrap_or_default(),
                overridden: self.legacy.base_url_overridden,
                invalid: false,
                dirty: false,
            },
            Some((text, clear)) => {
                let dirty = if *clear {
                    self.legacy.base_url_overridden
                } else {
                    *text != self.legacy.base_url.clone().unwrap_or_default()
                };
                FieldState {
                    text: text.clone(),
                    overridden: !*clear && !text.trim().is_empty(),
                    invalid: false,
                    dirty,
                }
            }
        };

        let max_uses_state = match &self.draft_max_uses {
            None => FieldState {
                text: self
                    .legacy
                    .max_uses
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                overridden: self.legacy.max_uses_overridden,
                invalid: false,
                dirty: false,
            },
            Some((text, clear)) => {
                let invalid = !*clear && parse_positive_int(text).is_err();
                let dirty = if *clear {
                    self.legacy.max_uses_overridden
                } else {
                    *text
                        != self
                            .legacy
                            .max_uses
                            .map(|v| v.to_string())
                            .unwrap_or_default()
                };
                FieldState {
                    text: text.clone(),
                    overridden: !*clear && !text.trim().is_empty(),
                    invalid,
                    dirty,
                }
            }
        };

        let search_billing = (search_kind == WebSearchKind::DeepSeek).then(|| {
            let mut adv = Vec::new();
            if self
                .api
                .search_base_url
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                adv.push("searchBaseURL");
            }
            if self
                .api
                .search_api_key_env
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                adv.push("searchApiKeyEnv");
            }
            let value = self
                .draft_search_billing
                .or(self.api.search_billing)
                .unwrap_or(WebBilling::Auto);
            WebBillingState {
                value,
                overridden: self.draft_search_billing.is_some()
                    || self.api.search_billing_overridden,
                advanced_override: adv,
            }
        });

        let fetch_billing = (fetch_kind == WebFetchKind::DeepSeek).then(|| {
            let mut adv = Vec::new();
            if self
                .api
                .fetch_base_url
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                adv.push("fetchBaseURL");
            }
            if self
                .api
                .fetch_api_key_env
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                adv.push("fetchApiKeyEnv");
            }
            let value = self
                .draft_fetch_billing
                .or(self.api.fetch_billing)
                .unwrap_or(WebBilling::Auto);
            WebBillingState {
                value,
                overridden: self.draft_fetch_billing.is_some() || self.api.fetch_billing_overridden,
                advanced_override: adv,
            }
        });

        let legacy_key = (search_kind == WebSearchKind::Legacy).then(|| {
            let ref_name = self.current_api_key_ref().to_string();
            let text = self
                .draft_api_key
                .as_ref()
                .filter(|(r, _)| *r == ref_name)
                .map(|(_, t)| t.clone())
                .unwrap_or_default();
            let dirty = !text.is_empty();
            WebApiKeyState {
                text,
                configured: self.credential.configured,
                writable: self.credential.writable,
                ref_name,
                dirty,
            }
        });

        let provider_dirty = self
            .draft_search_provider
            .as_deref()
            .is_some_and(|p| p != self.web.search_provider.as_deref().unwrap_or(""))
            || self
                .draft_fetch_provider
                .as_deref()
                .is_some_and(|p| p != self.web.fetch_provider.as_deref().unwrap_or(""));
        let billing_dirty = self
            .draft_search_billing
            .is_some_and(|b| b != self.api.search_billing.unwrap_or(WebBilling::Auto))
            || self
                .draft_fetch_billing
                .is_some_and(|b| b != self.api.fetch_billing.unwrap_or(WebBilling::Auto));
        let key_dirty = legacy_key.as_ref().is_some_and(|k| k.dirty);

        let dirty = provider_dirty
            || billing_dirty
            || count_state.dirty
            || base_url_state.dirty
            || max_uses_state.dirty
            || key_dirty;
        let invalid = count_state.invalid || max_uses_state.invalid;

        WebSearchCardState {
            available: self.web.availability == Availability::Ready,
            writable: self.web.writable,
            dirty,
            invalid,
            saving: self.saving,
            failed: self.failed,
            selection_blocked: invalid || self.failed,
            providers_failed: self.providers_failed,
            search: WebProviderSectionState {
                selected: search_selected,
                options: search_options,
                kind: search_kind,
                auto: self.web.base_search_provider.is_none(),
            },
            fetch: WebProviderSectionState {
                selected: fetch_selected,
                options: fetch_options,
                kind: fetch_kind,
                auto: self.web.base_fetch_provider.is_none(),
            },
            count: count_state,
            search_billing,
            fetch_billing,
            legacy_key,
            messages_base_url: base_url_state,
            max_uses: max_uses_state,
        }
    }

    pub fn begin_save(&mut self) -> Option<Vec<SaveMutation>> {
        let st = self.state();
        if !st.available || !st.dirty || st.invalid || self.saving {
            return None;
        }
        let mut out = Vec::new();
        if let Some(p) = &self.draft_search_provider {
            if p.as_str() != self.web.search_provider.as_deref().unwrap_or("") {
                let clearing =
                    p.is_empty() || self.web.base_search_provider.as_deref() == Some(p.as_str());
                out.push(SaveMutation::SetProvider {
                    capability: Capability::Search,
                    provider: (!clearing).then(|| p.clone()),
                    expected_revision: self.web.revision,
                });
            }
        }
        if let Some(p) = &self.draft_fetch_provider {
            if p.as_str() != self.web.fetch_provider.as_deref().unwrap_or("") {
                let clearing =
                    p.is_empty() || self.web.base_fetch_provider.as_deref() == Some(p.as_str());
                out.push(SaveMutation::SetProvider {
                    capability: Capability::Fetch,
                    provider: (!clearing).then(|| p.clone()),
                    expected_revision: self.web.revision,
                });
            }
        }
        if st.count.dirty {
            let val = match &self.draft_count {
                Some((_, true)) => None,
                Some((text, false)) => parse_positive_int(text).ok()?,
                None => None,
            };
            out.push(SaveMutation::SetCount {
                value: val,
                expected_revision: self.api.revision,
            });
        }
        if let Some(b) = self.draft_search_billing {
            if b != self.api.search_billing.unwrap_or(WebBilling::Auto) {
                let clearing = self.api.base_search_billing == Some(b);
                out.push(SaveMutation::SetBilling {
                    capability: Capability::Search,
                    billing: (!clearing).then_some(b),
                    expected_revision: self.api.revision,
                });
            }
        }
        if let Some(b) = self.draft_fetch_billing {
            if b != self.api.fetch_billing.unwrap_or(WebBilling::Auto) {
                let clearing = self.api.base_fetch_billing == Some(b);
                out.push(SaveMutation::SetBilling {
                    capability: Capability::Fetch,
                    billing: (!clearing).then_some(b),
                    expected_revision: self.api.revision,
                });
            }
        }
        if st.messages_base_url.dirty {
            let val = match &self.draft_base_url {
                Some((_, true)) => None,
                Some((text, false)) => {
                    let t = text.trim();
                    (!t.is_empty()).then(|| t.to_string())
                }
                None => None,
            };
            out.push(SaveMutation::SetLegacyBaseUrl {
                value: val,
                expected_revision: self.legacy.revision,
            });
        }
        if st.max_uses.dirty {
            let val = match &self.draft_max_uses {
                Some((_, true)) => None,
                Some((text, false)) => parse_positive_int(text).ok()?,
                None => None,
            };
            out.push(SaveMutation::SetLegacyMaxUses {
                value: val,
                expected_revision: self.legacy.revision,
            });
        }
        if let Some((ref_name, secret)) = &self.draft_api_key {
            if !secret.is_empty() {
                out.push(SaveMutation::WriteCredential {
                    ref_name: ref_name.clone(),
                    secret: secret.clone(),
                });
            }
        }
        if out.is_empty() {
            return None;
        }
        self.saving = true;
        self.failed = false;
        Some(out)
    }

    pub fn finish_save(&mut self, accepted: bool) {
        if !self.saving {
            return;
        }
        self.saving = false;
        if accepted {
            self.discard();
        } else {
            self.failed = true;
        }
    }
}

pub trait Registry {
    type Registration;
    fn register_locale(
        &mut self,
        namespace: &'static str,
        lookup: fn(Locale, &str) -> Option<&'static str>,
    ) -> Self::Registration;
    fn bind_scope(&mut self, namespace: &'static str) -> Self::Registration;
    fn while_served(&mut self, namespace: &'static str, entry: Entry) -> Self::Registration;
}

pub struct Entry {
    pub slot: &'static str,
    pub id: &'static str,
    pub order: i32,
    pub locale: &'static str,
    pub label: fn(Locale) -> &'static str,
}

pub fn mount<R: Registry>(registry: &mut R) -> [R::Registration; 5] {
    [
        registry.register_locale(LOCALE_NAMESPACE, locales::lookup),
        registry.bind_scope(WEB_NS),
        registry.bind_scope(WEB_API_NS),
        registry.bind_scope(WEB_SEARCH_NS),
        registry.while_served(
            WEB_NS,
            Entry {
                slot: SLOT,
                id: ENTRY_ID,
                order: ORDER,
                locale: LOCALE_NAMESPACE,
                label: |locale| copy(locale, "title"),
            },
        ),
    ]
}

fn copy(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key).expect("owned web search settings copy")
}

pub fn render_summary(locale: Locale) -> &'static str {
    copy(locale, "description")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    SelectProvider {
        capability: Capability,
        provider_id: String,
    },
    SelectBilling {
        capability: Capability,
        billing: WebBilling,
    },
    Edit {
        field: WebSearchField,
        text: String,
    },
    ResetField(WebSearchField),
    RetryProviders,
    Save,
    Discard,
}

pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

pub trait Input {
    fn render(
        &self,
        spec: InputSpec<'_>,
        dispatch: &Dispatch,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement;
}

pub struct InputSpec<'a> {
    pub field: WebSearchField,
    pub id: &'static str,
    pub label: &'static str,
    pub text: &'a str,
    pub secret: bool,
    pub writable: bool,
    pub invalid: bool,
    pub border: Rgba,
    pub fill: Rgba,
    pub ink: Rgba,
}

fn action_button(
    id: impl Into<dsh_ui_prelude::gpui::ElementId>,
    body: Div,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = dispatch.clone();
    let key = dispatch.clone();
    let key_gesture = gesture.clone();
    body.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(gesture.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_gesture.clone(), window, cx);
            }
        })
}

fn provider_label(locale: Locale, option: &WebProviderOption) -> String {
    let base = match option.id.as_str() {
        PROVIDER_API_SEARCH => copy(locale, "providerDeepSeek").to_string(),
        PROVIDER_LEGACY_SEARCH => copy(locale, "providerLegacy").to_string(),
        PROVIDER_LOCAL_FETCH => copy(locale, "providerLocal").to_string(),
        PROVIDER_API_FETCH => copy(locale, "providerDeepSeekFetch").to_string(),
        _ => option.title.clone().unwrap_or_else(|| option.id.clone()),
    };
    if option.missing {
        copy(locale, "providerMissing").replace("{id}", &base)
    } else {
        base
    }
}

fn render_provider_pills(
    capability: Capability,
    selected: &str,
    options: &[WebProviderOption],
    auto: bool,
    disabled: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut row = div().flex().flex_wrap().gap(px(6.0));
    let prefix = match capability {
        Capability::Search => "web-search-provider",
        Capability::Fetch => "web-fetch-provider",
    };

    if auto {
        let is_selected = selected.is_empty();
        let pill = div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(if is_selected {
                p.alias_brand_primary
            } else {
                p.alias_border_l1
            })
            .bg(if is_selected {
                p.alias_interactive_bg_hover
            } else {
                p.alias_bg_layer_2
            })
            .text_size(px(13.0))
            .text_color(p.alias_label_primary)
            .child(copy(locale, "providerAuto"));
        if !disabled {
            row = row.child(action_button(
                (prefix, 0usize),
                pill,
                Gesture::SelectProvider {
                    capability,
                    provider_id: String::new(),
                },
                dispatch,
                cx,
            ));
        } else {
            row = row.child(pill);
        }
    }

    for (idx, option) in options.iter().enumerate() {
        let is_selected = option.id == selected;
        let pill = div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(if is_selected {
                p.alias_brand_primary
            } else {
                p.alias_border_l1
            })
            .bg(if is_selected {
                p.alias_interactive_bg_hover
            } else {
                p.alias_bg_layer_2
            })
            .text_size(px(13.0))
            .text_color(p.alias_label_primary)
            .child(provider_label(locale, option));
        if !disabled {
            row = row.child(action_button(
                (prefix, idx + 1),
                pill,
                Gesture::SelectProvider {
                    capability,
                    provider_id: option.id.clone(),
                },
                dispatch,
                cx,
            ));
        } else {
            row = row.child(pill);
        }
    }
    row
}

fn render_billing_controls(
    capability: Capability,
    billing: &WebBillingState,
    disabled: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let locked = disabled || !billing.advanced_override.is_empty();
    let prefix = match capability {
        Capability::Search => "web-search-billing",
        Capability::Fetch => "web-fetch-billing",
    };
    let mut pills = div().flex().flex_wrap().gap(px(6.0));
    for (idx, choice, key) in [
        (0usize, WebBilling::Auto, "billingAuto"),
        (1usize, WebBilling::Account, "billingAccount"),
        (2usize, WebBilling::ApiKey, "billingApiKey"),
    ] {
        let active = billing.value == choice;
        let btn = div()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if active {
                p.alias_brand_primary
            } else {
                p.alias_border_l1
            })
            .bg(if active {
                p.alias_interactive_bg_hover
            } else {
                p.alias_bg_layer_2
            })
            .text_size(px(12.0))
            .text_color(p.alias_label_primary)
            .child(copy(locale, key));
        if !locked {
            pills = pills.child(action_button(
                (prefix, idx),
                btn,
                Gesture::SelectBilling {
                    capability,
                    billing: choice,
                },
                dispatch,
                cx,
            ));
        } else {
            pills = pills.child(btn);
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(copy(locale, "billing")),
        )
        .child(pills)
}

pub fn render_page(
    state: &WebSearchCardState,
    locale: Locale,
    input: &impl Input,
    dispatch: &Dispatch,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let p = cx.theme().palette;
    if !state.available {
        return div()
            .p(px(16.0))
            .text_size(px(13.0))
            .text_color(p.alias_label_tertiary)
            .child(copy(locale, "unavailable"));
    }

    let disabled = !state.writable || state.saving;
    let menu_disabled = disabled || state.selection_blocked;
    let mut root = div().flex().flex_col().gap(px(20.0)).w_full();

    if !state.writable {
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(p.alias_interactive_bg_hover)
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .child(copy(locale, "readOnly")),
        );
    }

    // Search section
    let mut search_sec = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(copy(locale, "searchSection")),
        )
        .child(render_provider_pills(
            Capability::Search,
            &state.search.selected,
            &state.search.options,
            state.search.auto,
            menu_disabled,
            locale,
            dispatch,
            cx,
        ));

    if state.providers_failed {
        search_sec = search_sec.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(locale, "providersLoadFailed"))
                .child(action_button(
                    "web-providers-retry",
                    div()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(p.alias_interactive_bg_hover)
                        .text_color(p.alias_label_primary)
                        .child(copy(locale, "providersRetry")),
                    Gesture::RetryProviders,
                    dispatch,
                    cx,
                )),
        );
    }

    if state.search.kind == WebSearchKind::DeepSeek {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(p.alias_bg_layer_1)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(copy(locale, "count")),
                    )
                    .child(input.render(
                        InputSpec {
                            field: WebSearchField::Count,
                            id: "plugin-config-web-search-count",
                            label: copy(locale, "count"),
                            text: &state.count.text,
                            secret: false,
                            writable: !disabled,
                            invalid: state.count.invalid,
                            border: if state.count.invalid {
                                p.alias_state_error_primary
                            } else {
                                p.alias_border_l1
                            },
                            fill: p.alias_bg_layer_2,
                            ink: p.alias_label_primary,
                        },
                        dispatch,
                        window,
                        cx,
                    )),
            );
        if let Some(billing) = &state.search_billing {
            panel = panel.child(render_billing_controls(
                Capability::Search,
                billing,
                disabled,
                locale,
                dispatch,
                cx,
            ));
        }
        search_sec = search_sec.child(panel);
    } else if state.search.kind == WebSearchKind::Legacy {
        if let Some(key_state) = &state.legacy_key {
            let panel = div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(p.alias_bg_layer_1)
                .child(input.render(
                    InputSpec {
                        field: WebSearchField::LegacyApiKey,
                        id: "plugin-config-web-search-key",
                        label: copy(locale, "credential"),
                        text: &key_state.text,
                        secret: true,
                        writable: key_state.writable && !state.saving,
                        invalid: false,
                        border: p.alias_border_l1,
                        fill: p.alias_bg_layer_2,
                        ink: p.alias_label_primary,
                    },
                    dispatch,
                    window,
                    cx,
                ))
                .child(input.render(
                    InputSpec {
                        field: WebSearchField::MessagesBaseUrl,
                        id: "plugin-config-web-search-endpoint",
                        label: copy(locale, "baseUrl"),
                        text: &state.messages_base_url.text,
                        secret: false,
                        writable: !disabled,
                        invalid: false,
                        border: p.alias_border_l1,
                        fill: p.alias_bg_layer_2,
                        ink: p.alias_label_primary,
                    },
                    dispatch,
                    window,
                    cx,
                ))
                .child(input.render(
                    InputSpec {
                        field: WebSearchField::MaxUses,
                        id: "plugin-config-web-search-max-uses",
                        label: copy(locale, "maxUses"),
                        text: &state.max_uses.text,
                        secret: false,
                        writable: !disabled,
                        invalid: state.max_uses.invalid,
                        border: if state.max_uses.invalid {
                            p.alias_state_error_primary
                        } else {
                            p.alias_border_l1
                        },
                        fill: p.alias_bg_layer_2,
                        ink: p.alias_label_primary,
                    },
                    dispatch,
                    window,
                    cx,
                ));
            search_sec = search_sec.child(panel);
        }
    }

    root = root.child(search_sec);

    // Fetch section
    let mut fetch_sec = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(copy(locale, "fetchSection")),
        )
        .child(render_provider_pills(
            Capability::Fetch,
            &state.fetch.selected,
            &state.fetch.options,
            state.fetch.auto,
            menu_disabled,
            locale,
            dispatch,
            cx,
        ));

    if let Some(billing) = &state.fetch_billing {
        fetch_sec = fetch_sec.child(
            div()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(p.alias_bg_layer_1)
                .child(render_billing_controls(
                    Capability::Fetch,
                    billing,
                    disabled,
                    locale,
                    dispatch,
                    cx,
                )),
        );
    }

    root = root.child(fetch_sec);

    if state.failed {
        root = root.child(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(locale, "saveFailed")),
        );
    }

    if state.writable {
        let can_save = state.dirty && !state.invalid && !state.saving;
        let save_btn = div()
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .bg(if can_save {
                p.alias_brand_primary
            } else {
                p.alias_interactive_bg_hover
            })
            .text_color(if can_save {
                p.alias_label_on_color
            } else {
                p.alias_label_tertiary
            })
            .child(if state.saving {
                copy(locale, "saving")
            } else {
                copy(locale, "save")
            });
        let save_el: AnyElement = if can_save {
            action_button("web-search-save", save_btn, Gesture::Save, dispatch, cx)
                .into_any_element()
        } else {
            save_btn.into_any_element()
        };
        root = root.child(div().flex().justify_end().child(save_el));
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for locale in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(locale, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn orders_official_providers_first_and_keeps_missing_selection() {
        let mut ctrl = WebSearchCardController::new(
            WebNamespaceSnapshot {
                availability: Availability::Ready,
                writable: true,
                revision: Some(1),
                search_provider: Some("removed-plugin".into()),
                fetch_provider: Some(PROVIDER_API_FETCH.into()),
                ..Default::default()
            },
            WebApiSnapshot {
                availability: Availability::Ready,
                writable: true,
                revision: Some(2),
                ..Default::default()
            },
            WebLegacySnapshot::default(),
        );
        ctrl.publish_providers(ProviderList {
            search: vec![
                WebProviderInfo {
                    id: "custom-search".into(),
                    title: Some("Custom".into()),
                    description: None,
                },
                WebProviderInfo {
                    id: PROVIDER_LEGACY_SEARCH.into(),
                    title: None,
                    description: None,
                },
                WebProviderInfo {
                    id: PROVIDER_API_SEARCH.into(),
                    title: None,
                    description: None,
                },
            ],
            fetch: vec![WebProviderInfo {
                id: PROVIDER_API_FETCH.into(),
                title: None,
                description: None,
            }],
        });
        let st = ctrl.state();
        let ids: Vec<&str> = st.search.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                PROVIDER_API_SEARCH,
                PROVIDER_LEGACY_SEARCH,
                "custom-search",
                "removed-plugin"
            ]
        );
        assert!(st.search.options.last().unwrap().missing);
    }

    #[test]
    fn stages_provider_count_billing_and_legacy_key_mutations() {
        let mut ctrl = WebSearchCardController::new(
            WebNamespaceSnapshot {
                availability: Availability::Ready,
                writable: true,
                revision: Some(5),
                search_provider: Some(PROVIDER_API_SEARCH.into()),
                fetch_provider: Some(PROVIDER_LOCAL_FETCH.into()),
                ..Default::default()
            },
            WebApiSnapshot {
                availability: Availability::Ready,
                writable: true,
                revision: Some(6),
                count: Some(5),
                ..Default::default()
            },
            WebLegacySnapshot {
                availability: Availability::Ready,
                writable: true,
                revision: Some(7),
                ..Default::default()
            },
        );
        ctrl.edit(WebSearchField::Count, "0".into());
        assert!(ctrl.state().invalid);
        assert!(ctrl.state().selection_blocked);
        assert!(ctrl.begin_save().is_none());

        ctrl.edit(WebSearchField::Count, "10".into());
        ctrl.select_billing(Capability::Search, WebBilling::ApiKey);
        let mutations = ctrl.begin_save().expect("valid mutations");
        assert!(mutations.contains(&SaveMutation::SetCount {
            value: Some(10),
            expected_revision: Some(6),
        }));
        assert!(mutations.contains(&SaveMutation::SetBilling {
            capability: Capability::Search,
            billing: Some(WebBilling::ApiKey),
            expected_revision: Some(6),
        }));
        ctrl.finish_save(true);
        assert!(!ctrl.state().dirty);
    }
}
