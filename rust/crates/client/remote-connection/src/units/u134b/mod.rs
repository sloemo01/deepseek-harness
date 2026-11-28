//! Anonymous browser pairing script generation.
//!
//! The anonymous login page is intentionally a browser document even in the
//! native migration because it is served before any authenticated application
//! shell exists. Rust owns deterministic generation of the exact self-contained
//! classic script; no Electron/WebView/React runtime is used by the native shell.
//! The function bodies below are the TypeScript oracle lowered with type-only
//! syntax removed at ES2022, preserving object creation, retry, cancellation,
//! event, and navigation semantics verbatim.

use serde::{Deserialize, Serialize};

/// Public, Host-configured bounds for anonymous recovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRecovery {
    #[serde(rename = "requestTtlMs")]
    pub request_ttl_ms: u64,
    #[serde(rename = "pollIntervalMs")]
    pub poll_interval_ms: u64,
    /// Bounds the complete response, including reading its body.
    #[serde(rename = "requestTimeoutMs")]
    pub request_timeout_ms: u64,
    /// Additional attempts after a transient failure.
    #[serde(rename = "maxRetries")]
    pub max_retries: u64,
    /// Caps exponential delays starting at `pollIntervalMs`.
    #[serde(rename = "retryMaxDelayMs")]
    pub retry_max_delay_ms: u64,
}

impl Default for PairingRecovery {
    fn default() -> Self {
        Self {
            request_ttl_ms: 120_000,
            poll_interval_ms: 1_000,
            request_timeout_ms: 10_000,
            max_retries: 2,
            retry_max_delay_ms: 8_000,
        }
    }
}

/// State names mirrored by the anonymous panel's `data-state` attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnonymousPairingState {
    Creating,
    Waiting,
    Cancelling,
    Replacing,
    Checking,
    Denied,
    Expired,
    Cancelled,
    Error,
}

/// Operations performed by the anonymous pairing state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnonymousPairingOperation {
    Request,
    Status,
    Cancel,
    Replace,
    Check,
}

pub const PAIRING_LOCALES_JSON: &str = r####"{"en":{"pairTitle":"Pair this device","pairHint":"After requesting, open Settings → Remote connection on another signed-in device. Match the pairing code and approve to sign in here automatically.","pairCreating":"Requesting approval…","pairWaiting":"Waiting for approval…","pairCancelling":"Cancelling this request…","pairReplacing":"Cancelling the previous request before requesting again…","pairChecking":"Checking sign-in status…","pairRecovering":"Reconnecting automatically…","pairRateLimited":"Too many requests. Retrying shortly…","pairRateLimitError":"Too many requests. Wait a moment, then request again.","pairCheckError":"Could not confirm sign-in. Check your connection, then request again.","pairCode":"Pairing code","pairRemaining":"Expires in {time}","pairDenied":"The request was denied. You can request again.","pairExpired":"The request expired. Request again.","pairError":"Could not complete pairing. Check your connection, then request again.","pairCreateError":"Could not request pairing. Check your connection, then request again.","pairCancel":"Cancel request","pairAgain":"Request again"},"zh":{"pairTitle":"配对此设备","pairHint":"申请后，在另一台已登录设备的“设置 → 远程连接”核对配对码并批准，此设备将自动登录。","pairCreating":"正在申请配对…","pairWaiting":"正在等待批准…","pairCancelling":"正在取消申请…","pairReplacing":"正在取消原申请，随后重新申请…","pairChecking":"正在确认登录状态…","pairRecovering":"正在自动重新连接…","pairRateLimited":"请求过于频繁，稍后自动重试…","pairRateLimitError":"请求过于频繁，请稍后重新申请","pairCheckError":"无法确认登录状态，请检查网络后重新申请","pairCode":"配对码","pairRemaining":"剩余时间：{time}","pairDenied":"申请已被拒绝，可以重新申请","pairExpired":"申请已过期，请重新申请","pairError":"无法完成配对，请检查网络后重新申请","pairCreateError":"无法申请配对，请检查网络后重新申请","pairCancel":"取消申请","pairAgain":"重新申请"}}"####;

pub const PAIRING_METHOD_LABELS_JSON: &str = r####"{"en":"Request to pair","zh":"申请配对","de":"Kopplung anfordern","es":"Solicitar vinculación","fr":"Demander l’association","ja":"ペアリングを申請","pt":"Solicitar pareamento","ru":"Запросить сопряжение"}"####;

pub const PAIRING_STYLES: &str = r####"
dsh-device-pairing {
  display: block;
  min-width: 0;
}

.dsh-device-pairing-pairing {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-width: 0;
  font-size: 13px;
  line-height: 1.5;
}

.dsh-device-pairing-panel {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.dsh-device-pairing-panel[hidden] {
  display: none;
}

.dsh-device-pairing-title {
  margin: 0;
  font-size: 14px;
  font-weight: 500;
}

.dsh-device-pairing-hint,
.dsh-device-pairing-message,
.dsh-device-pairing-countdown {
  margin: 0;
  color: var(--dsw-alias-label-secondary, color-mix(in srgb, currentColor 72%, transparent));
}

.dsh-device-pairing-countdown {
  flex: none;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.dsh-device-pairing-message {
  min-width: 0;
  overflow-wrap: anywhere;
}

.dsh-device-pairing-message[role='alert'],
.dsh-device-pairing-panel[data-state='denied'] .dsh-device-pairing-message,
.dsh-device-pairing-panel[data-state='expired'] .dsh-device-pairing-message {
  grid-column: 1 / -1;
  padding: 12px;
  border: 0.5px solid color-mix(in srgb, var(--dsh-pairing-banner-color) 40%, transparent);
  border-radius: var(--dsw-radius-lg, 12px);
  color: var(--dsw-alias-label-primary, light-dark(#222, #eee));
  line-height: 20px;
}

.dsh-device-pairing-message[role='alert'] {
  --dsh-pairing-banner-color: var(--dsw-alias-state-error-primary, light-dark(#ec1313, #f25a5a));
  background: color-mix(in srgb, var(--dsh-pairing-banner-color) 10%, transparent);
}

.dsh-device-pairing-panel[data-state='denied'] .dsh-device-pairing-message,
.dsh-device-pairing-panel[data-state='expired'] .dsh-device-pairing-message {
  --dsh-pairing-banner-color: var(--dsw-alias-state-warn-primary, light-dark(#bd720b, #e7a53c));
  background: var(--dsw-alias-state-warn-tertiary, color-mix(in srgb, var(--dsh-pairing-banner-color) 10%, transparent));
}

.dsh-device-pairing-code {
  padding: 8px 0;
  text-align: center;
  font-family: var(--ds-font-family-code, ui-monospace, SFMono-Regular, monospace);
  font-size: 24px;
  font-weight: 500;
  letter-spacing: 3px;
  overflow-wrap: anywhere;
  color: var(--dsw-alias-label-primary, light-dark(#222, #eee));
}

.dsh-device-pairing-feedback {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 8px;
}

.dsh-device-pairing-countdown {
  grid-column: 2;
}

.dsh-device-pairing-button {
  box-sizing: border-box;
  min-height: 44px;
  padding: 8px 12px;
  font: inherit;
  font-weight: 500;
  border: 0.5px solid var(--dsw-alias-border-l2, color-mix(in srgb, currentColor 16%, transparent));
  border-radius: var(--dsw-radius-sm, 8px);
  color: var(--dsw-alias-label-primary, light-dark(#222, #eee));
  background: var(--dsw-alias-bg-layer-1, light-dark(#fff, #232324));
  cursor: pointer;
}

.dsh-device-pairing-button:disabled {
  cursor: default;
}

.dsh-device-pairing-button:disabled:not(.dsh-device-pairing-primary) {
  color: var(--dsw-alias-label-tertiary, color-mix(in srgb, currentColor 48%, transparent));
}

.dsh-device-pairing-button:focus-visible {
  outline-style: solid;
  outline-offset: 2px;
}

.dsh-device-pairing-primary {
  font-size: 14px;
  line-height: 1.5;
  color: var(--dsw-alias-label-primary-foreground, light-dark(#fff, #222));
  background: var(--dsw-alias-button-primary-fill, light-dark(#222, #eee));
  border: 0;
}

@media (hover: hover) {
  .dsh-device-pairing-button:hover:not(:disabled) {
    background: var(--dsw-alias-interactive-bg-hover, light-dark(#f5f5f5, #303031));
  }

  .dsh-device-pairing-primary:hover:not(:disabled) {
    background: var(--dsw-alias-button-primary-hover, light-dark(#3c3c3d, #d4d4d4));
  }
}
"####;

pub const DEFINE_PAIRING_ELEMENT_JS: &str = r####"/**
 * Define the anonymous element from explicitly supplied browser code and public data.
 * Serialized into the public script; no runtime dependency may escape its parameters.
 * @param mount - instance-owned pairing interaction.
 * @param locales - public dictionaries selected by browser language.
 * @param labels - public request labels selected by browser language.
 * @param css - plugin-owned anonymous-page styles.
 * @param recovery - validated public timing and recovery limits.
 * @returns the registered element constructor.
 */
function definePairingElement(mount, locales, labels, css, recovery) {
    const styles = Object.fromEntries(['pairing', 'panel', 'title', 'hint', 'message', 'countdown', 'code', 'feedback', 'button', 'primary']
        .map(name => [name, `dsh-device-pairing-${name}`]));
    return ((Element) => {
        customElements.define('dsh-device-pairing', Element);
        return Element;
    })(class extends HTMLElement {
        dispose;
        /** Mount once per connection; reconnection starts without a retained credential. */
        connectedCallback() {
            if (this.dispose !== undefined)
                return;
            const view = this.ownerDocument.defaultView;
            if (view === null)
                return;
            const language = view.navigator.language.toLowerCase();
            const t = language.startsWith('zh') ? locales.zh : locales.en;
            const label = labels[language.replace(/-.*/, '')] ?? labels.en;
            this.dispose = mount(this, styles, t, label, {
                request: view.fetch.bind(view), navigate(url) { view.location.href = url; },
            }, recovery);
            const style = this.ownerDocument.createElement('style');
            style.textContent = css;
            this.prepend(style);
        }
        /** Release listeners, timers and requests when the method leaves the document. */
        disconnectedCallback() {
            this.dispose?.();
            this.dispose = undefined;
            this.replaceChildren();
        }
    });
}"####;

pub const MOUNT_PAIRING_JS: &str = r####"/**
 * Mount the anonymous controls with bounded, cancellable recovery and no authenticated Client modules.
 * Serialized into the public script: runtime dependencies stay inside this function or its parameters.
 * Native Promise chains keep Preview's async-lowering helpers out of the serialized function.
 * Creation retries reuse credentials generated before sending; replacement confirms the old request ended.
 * Unknown outcomes retain credentials. Expiry requires checking browser authorization before starting again.
 * @param method - the device-pairing method rendered by the anonymous page.
 * @param styles - anonymous pairing CSS classes.
 * @param t - localized interaction copy.
 * @param requestLabel - localized initial request action.
 * @param browser - fetch and navigation for this document.
 * @param recovery - validated Host timing and retry limits.
 * @returns disposer aborting requests, timers and document listeners.
 */
function mountPairing(method, styles, t, requestLabel, browser, recovery) {
    const doc = method.ownerDocument;
    const view = doc.defaultView;
    if (view === null)
        return () => { };
    const base = new URL('.', doc.baseURI);
    const { ticketOf, newCredential, button, current, show, stop, terminal, exchange, pause, read, fail, navigate, tick, execute, startRequest, cancelRequest, suspend, resume, } = {
        ticketOf(value, held) {
            if (typeof value !== 'object' || value === null)
                return undefined;
            const id = Reflect.get(value, 'id');
            const secret = Reflect.get(value, 'secret');
            const code = Reflect.get(value, 'code');
            const authority = Reflect.get(value, 'authority');
            const sourceIp = Reflect.get(value, 'sourceIp');
            const expiresInMs = Reflect.get(value, 'expiresInMs');
            const pollIntervalMs = Reflect.get(value, 'pollIntervalMs');
            if (id !== held.id || secret !== held.secret
                || typeof code !== 'string' || !/^[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{8}$/u.test(code)
                || typeof authority !== 'string' || authority.length === 0
                || (sourceIp !== null && typeof sourceIp !== 'string')
                || typeof expiresInMs !== 'number' || !Number.isSafeInteger(expiresInMs) || expiresInMs <= 0
                || typeof pollIntervalMs !== 'number' || !Number.isSafeInteger(pollIntervalMs) || pollIntervalMs <= 0)
                return undefined;
            return { ...held, code, authority, sourceIp, expiresInMs, pollIntervalMs };
        },
        newCredential() {
            // getRandomValues also works on the supported plain-HTTP login page.
            const bytes = view.crypto.getRandomValues(new Uint8Array(16));
            const uuid = new DataView(bytes.buffer);
            uuid.setUint8(6, (uuid.getUint8(6) & 15) | 64);
            uuid.setUint8(8, (uuid.getUint8(8) & 63) | 128);
            const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('');
            const id = `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
            const secret = view.btoa(String.fromCharCode(...view.crypto.getRandomValues(new Uint8Array(32))))
                .replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '');
            return { id, secret };
        },
        button(id, text) {
            const element = doc.createElement('button');
            element.id = id;
            element.type = 'button';
            element.className = styles.button ?? '';
            element.textContent = text;
            return element;
        },
        current(version) { return active && version === generation; },
        show(state, text = messages[state]) {
            const elapsed = credential !== undefined && performance.now() >= deadline;
            panel.hidden = state === 'cancelled';
            panel.dataset.state = state;
            message.textContent = text;
            message.setAttribute('role', state === 'error' ? 'alert' : 'status');
            code.hidden = ticket === undefined;
            code.textContent = ticket === undefined ? '' : `${ticket.code.slice(0, 4)} ${ticket.code.slice(4)}`;
            remaining.hidden = ticket === undefined || elapsed || state === 'error';
            cancel.hidden = credential === undefined || elapsed || state === 'error' || state === 'checking';
            cancel.disabled = busy && state !== 'creating';
            start.textContent = state === 'creating' ? t.pairCreating : state === 'cancelled' ? requestLabel : t.pairAgain;
            start.disabled = busy;
        },
        stop() {
            generation++;
            clearTimeout(timer);
            clearTimeout(countdown);
            controller.abort();
            controller = new AbortController();
            busy = false;
        },
        terminal(state) {
            stop();
            credential = undefined;
            ticket = undefined;
            show(state);
        },
        exchange(operation, held, signal) {
            const attempt = new AbortController();
            return new Promise((resolve) => {
                let settled = false;
                const { finish, abort } = {
                    finish(reply) {
                        if (settled)
                            return;
                        settled = true;
                        clearTimeout(timeout);
                        signal.removeEventListener('abort', abort);
                        resolve(reply);
                    },
                    abort() { attempt.abort(); finish(); },
                };
                const timeout = setTimeout(abort, recovery.requestTimeoutMs);
                signal.addEventListener('abort', abort, { once: true });
                Promise.resolve().then(() => browser.request(operation === 'check' ? base : new URL(`pairing/${operation}`, base), {
                    method: operation === 'check' ? 'HEAD' : 'POST', credentials: 'same-origin', cache: 'no-store',
                    redirect: 'error', signal: attempt.signal,
                    ...(operation === 'check' ? {} : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(held) }),
                })).then((response) => {
                    if (operation === 'check' || response.status !== 200) {
                        finish({ status: response.status, value: undefined });
                        attempt.abort();
                        return;
                    }
                    return response.json().then((value) => { finish({ status: response.status, value }); });
                }).catch(() => { finish(); });
            });
        },
        pause(delay, signal) {
            return new Promise((resolve) => {
                const { finish } = {
                    finish() { clearTimeout(wait); signal.removeEventListener('abort', finish); resolve(); },
                };
                const wait = setTimeout(finish, delay);
                signal.addEventListener('abort', finish, { once: true });
            });
        },
        read(operation, held, state, signal, failures = 0) {
            return exchange(operation, held, signal).then((reply) => {
                if (signal.aborted)
                    return undefined;
                if (reply !== undefined && reply.status !== 429 && reply.status < 500)
                    return reply;
                if (failures === recovery.maxRetries)
                    return reply;
                show(state, reply?.status === 429 ? t.pairRateLimited : t.pairRecovering);
                return pause(Math.min(recovery.retryMaxDelayMs, recovery.pollIntervalMs * 2 ** failures), signal)
                    .then(() => signal.aborted ? undefined : read(operation, held, state, signal, failures + 1));
            });
        },
        fail(text, reply) { stop(); show('error', reply?.status === 429 ? t.pairRateLimitError : text); },
        navigate() {
            stop();
            credential = undefined;
            ticket = undefined;
            browser.navigate(base.href);
        },
        tick(held) {
            const milliseconds = deadline - performance.now();
            if (milliseconds <= 0) {
                void execute(operation === 'replace' || operation === 'cancel' ? operation : 'check', held);
                return;
            }
            const seconds = Math.ceil(milliseconds / 1000);
            remaining.textContent = t.pairRemaining.replace('{time}', `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`);
            countdown = setTimeout(() => { tick(held); }, Math.min(1000, milliseconds));
        },
        execute(next, held) {
            stop();
            operation = next;
            const version = generation;
            const signal = controller.signal;
            const expiring = next === 'check' || performance.now() >= deadline;
            busy = expiring || next !== 'status';
            const state = expiring ? 'checking' : next === 'request' ? 'creating' : next === 'replace' ? 'replacing' : next === 'cancel' ? 'cancelling' : 'waiting';
            show(state);
            const admission = expiring ? read('check', held, state, signal).then((reply) => {
                if (!current(version))
                    return;
                if (reply?.status === 200) {
                    navigate();
                    return;
                }
                if (reply?.status !== 401)
                    fail(t.pairCheckError, reply);
                // A 401 alone cannot retire a Host request that outlives the browser's deadline.
            }) : Promise.resolve();
            return admission.then(() => {
                if (!current(version))
                    return;
                if (!expiring)
                    tick(held);
                const creation = ticket === undefined ? read('request', held, state, signal).then((reply) => {
                    if (!current(version))
                        return undefined;
                    const received = reply?.status === 200 ? ticketOf(reply.value, held) : undefined;
                    if (received === undefined) {
                        fail(t.pairCreateError, reply);
                        return undefined;
                    }
                    ticket = received;
                    deadline = Math.min(deadline, performance.now() + received.expiresInMs);
                    clearTimeout(countdown);
                    if (!expiring) {
                        if (performance.now() >= deadline) {
                            void execute(next === 'request' ? 'check' : next, held);
                            return undefined;
                        }
                        tick(held);
                    }
                    return received;
                }) : Promise.resolve(ticket);
                return creation.then((received) => {
                    if (!current(version) || received === undefined)
                        return;
                    if (next === 'request' && !expiring) {
                        busy = false;
                        show('waiting');
                        timer = setTimeout(() => { void execute('status', held); }, received.pollIntervalMs);
                        return;
                    }
                    return read(next === 'status' && !expiring ? 'status' : 'cancel', held, state, signal).then((reply) => {
                        if (!current(version))
                            return;
                        const status = typeof reply?.value === 'object' && reply.value !== null ? Reflect.get(reply.value, 'status') : undefined;
                        if (reply?.status === 200 && status === 'completed') {
                            navigate();
                            return;
                        }
                        if (reply?.status === 200 && status === 'expired' && !expiring) {
                            deadline = performance.now();
                            void execute(next === 'replace' || next === 'cancel' ? next : 'check', held);
                            return;
                        }
                        if (reply?.status === 200 && (status === 'denied' || status === 'cancelled' || status === 'expired')) {
                            terminal(expiring ? next === 'cancel' ? 'cancelled' : 'expired' : status);
                            if (next === 'replace')
                                startRequest();
                            return;
                        }
                        if (next === 'status' && reply?.status === 200 && status === 'pending') {
                            show('waiting');
                            timer = setTimeout(() => { void execute('status', held); }, received.pollIntervalMs);
                        }
                        else
                            fail(t.pairError, reply);
                    });
                });
            });
        },
        startRequest() {
            if (!active || busy)
                return;
            if (credential === undefined) {
                credential = newCredential();
                deadline = performance.now() + recovery.requestTtlMs;
                void execute('request', credential);
            }
            else
                void execute('replace', credential);
        },
        cancelRequest() {
            if (active && credential !== undefined && (!busy || operation === 'request'))
                void execute('cancel', credential);
        },
        suspend() { active = false; stop(); },
        resume() {
            if (active)
                return;
            active = true;
            if (credential !== undefined)
                void execute(ticket === undefined ? 'request' : 'status', credential);
        },
    };
    const section = doc.createElement('section');
    section.className = styles.pairing ?? '';
    section.setAttribute('aria-labelledby', 'auth-pair-title');
    const title = doc.createElement('h2');
    title.id = 'auth-pair-title';
    title.className = styles.title ?? '';
    title.textContent = t.pairTitle;
    const start = button('auth-pair-request', requestLabel);
    start.className = `${styles.button ?? ''} ${styles.primary ?? ''}`.trim();
    const panel = doc.createElement('div');
    panel.id = 'auth-pair-panel';
    panel.className = styles.panel ?? '';
    panel.hidden = true;
    const hint = doc.createElement('p');
    hint.className = styles.hint ?? '';
    hint.textContent = t.pairHint;
    const message = doc.createElement('p');
    message.className = styles.message ?? '';
    message.setAttribute('role', 'status');
    const code = doc.createElement('code');
    code.id = 'auth-pair-code';
    code.className = styles.code ?? '';
    code.setAttribute('aria-label', t.pairCode);
    code.hidden = true;
    const remaining = doc.createElement('p');
    remaining.id = 'auth-pair-countdown';
    remaining.className = styles.countdown ?? '';
    remaining.setAttribute('role', 'timer');
    remaining.setAttribute('aria-live', 'off');
    remaining.hidden = true;
    const feedback = doc.createElement('div');
    feedback.className = styles.feedback ?? '';
    const cancel = button('auth-pair-cancel', t.pairCancel);
    cancel.hidden = true;
    feedback.append(message, remaining);
    panel.append(feedback);
    section.append(title, hint, code, start, cancel, panel);
    method.replaceChildren(section);
    let credential;
    let ticket;
    let controller = new AbortController();
    let timer;
    let countdown;
    let deadline = 0;
    let busy = false;
    let active = true;
    let generation = 0;
    let operation = 'request';
    const messages = {
        creating: t.pairCreating, waiting: t.pairWaiting, cancelling: t.pairCancelling, replacing: t.pairReplacing,
        checking: t.pairChecking, denied: t.pairDenied, expired: t.pairExpired, cancelled: '', error: t.pairError,
    };
    start.addEventListener('click', startRequest);
    cancel.addEventListener('click', cancelRequest);
    view.addEventListener('pagehide', suspend);
    view.addEventListener('pageshow', resume);
    return () => {
        suspend();
        credential = undefined;
        ticket = undefined;
        start.removeEventListener('click', startRequest);
        cancel.removeEventListener('click', cancelRequest);
        view.removeEventListener('pagehide', suspend);
        view.removeEventListener('pageshow', resume);
    };
}"####;

/// Escape every `<` in one JSON fragment exactly like the public script emitter.
/// This prevents locale, style, or recovery data from closing the embedding script element.
pub fn escape_script_json(json: &str) -> String {
    json.replace('<', "\\u003c")
}

/// Function.prototype.toString starts at the function declaration, not its preceding JSDoc.
fn function_source<'a>(source: &'a str, name: &str) -> &'a str {
    let needle = format!("function {name}");
    let start = source
        .find(&needle)
        .expect("lowered function declaration exists");
    &source[start..]
}

/// Serialize the self-contained browser entry and its public dictionaries and styles.
///
/// The output shape is `(<definePairingElement>)(<mountPairing>,<locales>,<labels>,<css>,<recovery>);`.
/// It intentionally has no authenticated Client dependency or module-loader escape.
pub fn render_pairing_script(recovery: PairingRecovery) -> String {
    let recovery_json = serde_json::to_string(&recovery).expect("pairing recovery is serializable");
    let data = [
        PAIRING_LOCALES_JSON.to_owned(),
        PAIRING_METHOD_LABELS_JSON.to_owned(),
        serde_json::to_string(PAIRING_STYLES).expect("CSS is serializable"),
        recovery_json,
    ]
    .join(",");
    format!(
        "({})({},{});",
        function_source(DEFINE_PAIRING_ELEMENT_JS, "definePairingElement"),
        function_source(MOUNT_PAIRING_JS, "mountPairing"),
        escape_script_json(&data)
    )
}

/// Validate a server pairing ticket exactly as the anonymous runtime does before trusting it.
/// This platform-neutral helper is used by tests and by any native diagnostic adapter.
pub fn valid_anonymous_ticket(value: &serde_json::Value, held_id: &str, held_secret: &str) -> bool {
    let object = value.as_object();
    let Some(object) = object else { return false };
    let code = object.get("code").and_then(|v| v.as_str());
    let authority = object.get("authority").and_then(|v| v.as_str());
    let source_ip = object.get("sourceIp");
    let expires = object.get("expiresInMs").and_then(|v| v.as_u64());
    let poll = object.get("pollIntervalMs").and_then(|v| v.as_u64());
    object.get("id").and_then(|v| v.as_str()) == Some(held_id)
        && object.get("secret").and_then(|v| v.as_str()) == Some(held_secret)
        && code.is_some_and(|code| {
            code.len() == 8
                && code
                    .bytes()
                    .all(|b| matches!(b, b'2'..=b'9' | b'A'..=b'H' | b'J'..=b'N' | b'P'..=b'Z'))
        })
        && authority.is_some_and(|authority| !authority.is_empty())
        && source_ip.is_some_and(|ip| ip.is_null() || ip.is_string())
        && expires.is_some_and(|milliseconds| milliseconds > 0)
        && poll.is_some_and(|milliseconds| milliseconds > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_is_self_contained_and_embeds_exact_public_contract() {
        let script = render_pairing_script(PairingRecovery {
            request_ttl_ms: 10_000,
            poll_interval_ms: 1_000,
            request_timeout_ms: 5_000,
            max_retries: 2,
            retry_max_delay_ms: 2_000,
        });
        assert!(script.starts_with("(function definePairingElement"));
        assert!(script.contains("customElements.define('dsh-device-pairing', Element);"));
        assert!(
            script.contains(
                "function mountPairing(method, styles, t, requestLabel, browser, recovery)"
            )
        );
        assert!(script.contains("new URL(`pairing/${operation}`, base)"));
        assert!(script.contains("Pair this device"));
        assert!(script.contains("申请配对"));
        assert!(script.contains(".dsh-device-pairing-code"));
        assert!(script.contains("\"requestTtlMs\":10000"));
        assert!(!script.contains("export function"));
        assert!(!script.contains("require("));
        assert!(!script.contains("__ModuleLoader__"));
    }

    #[test]
    fn json_escaping_prevents_script_close() {
        let input = "{\"title\":\"</script><img src=x>\"}";
        let expected = "{\"title\":\"\\u003c/script>\\u003cimg src=x>\"}";
        assert_eq!(escape_script_json(input), expected);
    }

    #[test]
    fn ticket_validation_matches_wire_contract() {
        let ticket = serde_json::json!({
            "id":"id","secret":"secret","code":"ABCD2345","authority":"https://host.example",
            "sourceIp":null,"expiresInMs":10000,"pollIntervalMs":1000
        });
        assert!(valid_anonymous_ticket(&ticket, "id", "secret"));
        assert!(!valid_anonymous_ticket(&ticket, "other", "secret"));
        ticket.as_object().unwrap().get("code").unwrap();
        let invalid = serde_json::json!({
            "id":"id","secret":"secret","code":"ABCD10IO","authority":"https://host.example",
            "sourceIp":null,"expiresInMs":10000,"pollIntervalMs":1000
        });
        assert!(!valid_anonymous_ticket(&invalid, "id", "secret"));
    }
}
