# Protocol and Persistence Contracts Audit (`gpui-rust-rewrite`)

**Track:** Protocol and Persistence Contracts (Fusion Subagent 3 of 4)
**Base Branch:** `gpui-rust-rewrite`
**Scope:** Remote RPC, HTTP routes, WebSocket streams, authentication/admission, SDK/ACP surfaces, config semantics, SQLite/JSONL/session persistence, event ordering, attachments/spill/workspace/credentials/identity storage, versioning/compatibility, and Rust migration risks.

> **Current Rust Baseline (`gpui-rust-rewrite`):** All 19 protocol/persistence crates under `rust/crates/` (`api/gateway`, `api/session-controller`, `host/webserver`, `host/authentication-token`, `sdk/protocol`, `sdk/server`, `acp/acp`, `session/session-persistence-sqlite`, `session/session-persistence-jsonl`, `session/session-format-catalog`, `session-query/session-query-sqlite`, `storage/storage-sqlite`, `storage/storage-json`, `attachment/attachment-local`, `spill/spill-local`, `workspace/workspace`, `boot/app-boot`, `settings/settings`, `credentials/credentials-local`) currently contain only 11–19 line placeholder scaffolds. Every contract below must be implemented from scratch in Rust with wire- and disk-level parity.

---

## 1. Remote RPC Wire Contract (`client/connection` + `api/gateway` + `typert/protocol`)

### 1.1 Unary HTTP RPC Envelopes
- **Source:** `packages/client/connection/src/rpc.ts`, `rpc-schema.ts`, `rpc-host.ts`, `api-path.ts`, `http-bridge.ts`.
- **Shared Channel Prefix:** `API_PATH = '/api'` (`packages/client/connection/src/api-path.ts`). Additional channels registered via `HostConnectionRpc.handle(channel, handler)` must match `/^\/[A-Za-z0-9._~-]+$/` and cannot be `/api` (`rpc-host.ts:30,328-332`).
- **Endpoint Naming:** Path below channel (`/<channel>/<endpoint>`), split on `/`; every segment must match `/^[A-Za-z0-9_$.-]+$/` and must not be `''`, `.`, or `..` (`rpc-host.ts:31,294-303`).
- **HTTP Method & Media Type:** `POST` only (other methods → `404 'not found'`). `Content-Type` essence must be `application/json` (else `415 'content type must be application/json'`). Unparsable JSON → `400 'body is not JSON'`. Unhandled handler exception → `500 'handler failure: ...'`.
- **Buffered Body Cap:** `DEFAULT_MAX_REQUEST_BODY_BYTES = 300 * 1024 * 1024` (300 MiB, sized for 200 MiB base64 images + envelope headroom). Exceeding `Content-Length` or streamed byte count returns `413` with `Connection: close` and destroys the socket (`http-bridge.ts:15,61-81`).

```ts
// Client → Host (POST /api/<namespace>/<method>)
interface ClientRequest {
  readonly type: 'client-request'
  readonly rpcId: RpcId        // caller-minted correlation ID (Branded<'rpc-id'>); responder echoes verbatim
  readonly method: string      // MUST equal URL endpoint; mismatch → ok:false, code:'gateway/bad-request'
  readonly payload: unknown    // validated by endpoint owner (Typert codec)
}

// Host → Client (200 application/json)
interface ServerResponse {
  readonly type: 'server-response'
  readonly rpcId: RpcId        // echoes request rpcId, or 'invalid-request' when envelope lacks string rpcId
  readonly result:
    | { readonly ok: true; readonly value: unknown }
    | { readonly ok: false; readonly error: { readonly code: string; readonly message: string; readonly details: Record<string, unknown> } }
}
```

### 1.2 Binary Attachment Multipart Framing
- **Source:** `packages/client/connection/src/rpc-host.ts:309-326`, `rpc.ts:31-46`.
- When a successful `ConnectionRpcHandlerResult` carries non-empty `attachments: ConnectionRpcAttachment[]` (`{ path: (string | number)[], bytes: Uint8Array }`), the Host responds with `multipart/form-data`:
  - Binary parts named `bytes-0`, `bytes-1`, … containing raw bytes.
  - JSON part named `metadata` containing `{ ...ServerResponse, attachments: [{ path: (string | number)[], codec: 'bytes', part: 'bytes-<i>' }] }`.
  - Binary fields in `result.value` hold `null` placeholders at each `path`.

### 1.3 Gateway Error Codes & Resource Access Model
- **Source:** `packages/api/gateway/src/remote-error-codes.ts`, `packages/api/gateway/src/access.ts`, `packages/typert/protocol/src/types.ts`, `remote-error.ts`, `remote-access.ts`.
- **Error Details Shape:** `TypertGatewayFaultDetails = { endpoint: string; field?: string }`.
- **Exact Gateway Codes (21 + `gateway/bad-request`, `gateway/internal`):**
  `gateway/ambiguous-endpoint`, `gateway/arguments-invalid`, `gateway/binding-invalid`, `gateway/context-failed`, `gateway/context-not-found`, `gateway/context-unavailable`, `gateway/definition-unavailable`, `gateway/input-invalid`, `gateway/interactions-forbidden`, `gateway/invocation-unavailable`, `gateway/lookup-failed`, `gateway/lookup-not-found`, `gateway/lookup-unavailable`, `gateway/method-unavailable`, `gateway/peer-disposed`, `gateway/protocol`, `gateway/provider-mismatch`, `gateway/result-invalid`, `gateway/service-unavailable`, `gateway/signature-invalid`, `gateway/uplink-overflow`.
- **Resource Access Resolution (`access.ts:40-104`):**
  - Precedence per resource kind: method `resources` reader > lookup parameters / Context receiver identity > registered default resource resolver / default field.
  - No resources touched → `[{ kind: 'global' }]`.
  - Any reader/resolver throw, empty array from reader, array from default field/resolver, or non-string/empty ID → `undefined` (denied).
  - Exact Fetch routes (`connection.fetch.register`) bypass Gateway resource checks and enforce `peer.principal.kind === 'owner'` (otherwise `403 'forbidden'`, `rpc-host.ts:154-158`).

---

## 2. WebSocket Stream Multiplexer & Forwarded Events (`api/gateway`)

- **Source:** `packages/api/gateway/src/stream-protocol.ts`, `stream-server.ts`, `index.ts`.
- **Upgrade Path:** Exact match `REMOTE_STREAM_MUX_PATH = '/api/remote.mux'` (`auth: 'required'`).
- **Transport Framing:** UTF-8 JSON text frames ONLY. Binary WebSocket frames close the socket with `1003 'text messages required'`. Malformed JSON, extra/missing keys (strict `exactKeys` validation), or duplicate active `streamId` on `open` close the socket with `1008 'invalid Remote stream request'`.
- **Peer Lifecycle Binding:** Socket is bound to the `PeerScope` admitted at upgrade; disposing the Peer closes the socket with `1001 'peer left'` (`stream-server.ts:516-522`).

### 2.1 Stream Mux Wire Frames

```ts
// Client → Host (strict exact-key objects)
type RemoteStreamClientMessage =
  | { type: 'open'; streamId: string; endpoint: string; payload: unknown }
  | { type: 'item'; streamId: string; value?: unknown }   // value must be lossless JSON
  | { type: 'end'; streamId: string }                     // uplink half-close (idempotent)
  | { type: 'cancel'; streamId: string }                  // cancel stream

// Host → Client (strict exact-key objects)
type RemoteStreamServerMessage =
  | { type: 'item'; streamId: string; value?: unknown }
  | { type: 'error'; streamId: string; error: { code: string; message: string; details: object } }
  | { type: 'end'; streamId: string }
```

### 2.2 Backpressure, Heartbeats, and Compression
- **Heartbeat:** Ping every `websocketHeartbeatIntervalMs` (default `2000` ms). `MAX_MISSED_HEARTBEATS = 2`; on 2 missed pings, `setImmediate` re-checks and terminates socket (`stream-server.ts:42,135-154`). Pong, any received frame, or completion of an asynchronous/buffered downlink write resets missed count.
- **Uplink Inbox Cap:** `streamInboxBytes` (default `262_144` = 256 KiB per logical stream). Overflow fails stream with `RemoteError('gateway/uplink-overflow')`; `item` after `end` fails with `RemoteError('gateway/protocol')`. `item`/`end`/`cancel` for unknown/closed `streamId` are silently dropped.
- **Downlink Outbox Cap:** `streamOutboxBytes` (default `1_048_576` = 1 MiB per connection). Connection-wide FIFO write queue; when `queuedBytes > streamOutboxBytes`, all streams pause reading their sources until drained (cancelled streams abort immediately).
- **Compression:** `websocketCompression` defaults to `'deflate'` (`permessage-deflate`, zlib level 1); per-frame `compress: compression && text.length >= 1024`.
- **Terminal Failure Delivery:** If writing an `error` frame fails, socket closes with `1011 'Remote stream failure could not be delivered'`.

### 2.3 Gateway Forwarded Cordis Events (`$events` / `$events/result`)
- **Stream Open:** Client opens logical stream `endpoint = '$events'`, `payload = { args: {} }`.
- **Downlink Frames (`RemoteEventDownlinkFrame`):**
  1. First item: `{ type: 'ready', clientId: RemoteEventClientId, host: { home: string } }`.
  2. Broadcast: `{ type: 'emit', event: string, args: unknown[] }`.
  3. Agent-scoped waterfall (only sent to `owner` Peers with `interactions === 'answer'`): `{ type: 'waterfall', event: string, eventId: RemoteEventId, agentId: RemoteEventAgentId, request: Record<string, unknown> }` (Host strips `agent` and `signal` before JSON projection).
  4. Cancellation: `{ type: 'cancel', eventId: RemoteEventId }`.
- **Uplink Result:** Client sends unary POST `/api/$events/result` with strict keys `{ clientId, eventId, outcome }`, where `outcome` is `{ kind: 'next' }`, `{ kind: 'result', value? }`, or `{ kind: 'rejected', error: { name, message, code?, details? } }`.

---

## 3. HTTP Route Inventory & WebServer Semantics (`host/webserver`)

### 3.1 WebServer Core Contracts (`packages/host/webserver/src/index.ts`)
- **Bind Address Enforcement:** `host` MUST be a concrete IPv4 or IPv6 literal (`isIP(host) !== 0`). Wildcard addresses (`0.0.0.0`, `::`, `::ffff:0.0.0.0`) are rejected at load to prevent unintended network RCE exposure (`index.ts:256-269,434-441`). Mixed IPv6 dotted-quad tails (`::0.0.0.1`) are normalized via `withHexTail` so `ipaddr.js` matches `getaddrinfo`/`listen`.
- **TLS:** Optional `{ certFile, keyFile }` PEM pair read once at startup; empty/invalid/mismatched material fails activation (never falls back to HTTP).
- **Compression:** `compression: 'none' | 'gzip'` (default `'none'`), `compressionLevel: 1` (0..9), `compressionThresholdBytes: 1024`. Skips `Content-Range` and `text/event-stream`; explicitly enables `multipart/form-data`.
- **Dispatch Precedence:** `webserver/request` waterfall listeners → exact named routes → longest prefix named route → fallback route → `404`. Duplicate paths in the same route table throw. Upgrades match exact path only; unmatched upgrades close socket. Admission refusals carry `Cache-Control: no-store`.

### 3.2 Complete Registered Route Table

| Route / Prefix | Kind | Methods | Auth | Owner Package | Purpose / Notes |
|---|---|---|---|---|---|
| `/` | `exact` | GET/HEAD | `anonymous` (or middleware) | `client/remote-connection` / `host/authentication-token` | Token exchange (`/?token=...` → `303 ./` + `Set-Cookie`), QR login page (`/?login=qr`), or index HTML |
| `/connect` | `exact` | GET | `anonymous` | `host/authentication-token` | API peer launch-token exchange (`?token=...&interactions=answer\|none` → `302 ./api/remote.mux` + v2 cookie) |
| `/api` | `prefix` | POST (RPC) / exact Fetch | `required` | `client/connection` | Shared RPC channel + exact Fetch routes below |
| `/api/remote.mux` | `upgrade` | WS | `required` | `api/gateway` (+ `authentication-token` 1-socket/API-peer 409 guard) | Multiplexed Remote streams & `$events` |
| `/api/file` | `exact` Fetch | GET, HEAD | `required` (owner) | `api/session-controller` (`media-references.ts`) | Bounded file read (`?path=<abs>&v=<ver>`); redirects `302` to `?path&v` when version missing/stale; `CSP: sandbox; default-src 'none'`; immutable 1yr cache when versioned |
| `/api/file-upload` (`FILE_UPLOAD_PATH`) | `exact` Fetch | POST (`streaming`) | `required` (owner) | `client/file-upload` | Streaming raw file/image upload into attachment store + staged receipts |
| `/api/present/*`, `/api/changes/*` | `exact` Fetch | GET, POST | `required` (owner) | `client/ui-deliverables` (`present-open.ts`) | Workspace desktop metadata, change summaries, diffs, open file |
| `/api/plugin-manager/*` (`DETAIL_FILE_PATH`) | `exact` Fetch | GET | `required` (owner) | `boot/plugin-manager` | Bundle detail Markdown/image assets |
| `/api/plugin-market/*` (`DETAIL_FILE_PATH`) | `exact` Fetch | GET | `required` (owner) | `boot/plugin-market` | Market detail Markdown/image assets |
| `/pairing/request`, `/pairing/status`, `/pairing/cancel` | `exact` | POST | `anonymous` | `client/remote-connection` (`pairing-routes.ts`) | Remote pairing ticket lifecycle; 1 KiB body cap (`413` + `Connection: close`), `{ id: uuid, secret: 43-char base64url }` |
| `/pairing/client.js` | `exact` | GET, HEAD | `anonymous` | `client/remote-connection` (`anonymous-assets.ts`) | Pre-auth pairing browser script |
| `/open-in-app/*` | `exact` / `prefix` | GET, POST | `required` (owner) | `host/open-in-app` | Installed app list, app icons (1h cache), launch file in external app |
| `PLUGIN_ROUTE` | `prefix` | GET, HEAD | `anonymous` | `client/modules` | Dynamic client plugin bundles and static assets |
| Fallback (`/*`) | `fallback` | GET, HEAD | `required` | `host/frontend-static` | Built web SPA assets + `webserver/index-inject` |
| Experimental routes | various | various | various | `experimental/{timeline,liveshare,inspector,webhook-github,deepseek-chat-import}` | Feature-gated RPC/Fetch/WS routes |

---

## 4. Authentication, Browser-Trust Fence & Admission

### 4.1 Browser-Trust Fence (`packages/client/connection/src/api-request-trust.ts`)
Applied to **every** HTTP and WebSocket upgrade request before credential verification (`webserver/authorize` bail event → `403` on failure):
1. **Host Fence (DNS-rebinding defense):** `Host` header MUST be present, parse as WHATWG special-scheme URL authority, and match one of:
   - Loopback hostname (`127.0.0.0/8`, `::1`, `localhost`, etc. via `isLoopbackHostname`), OR
   - Listener's own bind IP literal (port-insensitive, `%zone` stripped), OR
   - Configured `trustedHosts` entry (validated at load by `assertTrustedAuthority`: strict canonical `host` or `host:port`, no paths/userinfo/whitespace/zero-padded ports; port-less matches any port, explicit port matches exact port).
2. **Cross-Site Fence:** `Sec-Fetch-Site: cross-site` → immediate `403`.
3. **Origin Fence:** If `Origin` header is present, it MUST parse as `http:` or `https:` (rejects `null`, `file:`, etc.) and `originUrl.host === parseAuthority(host, originUrl.protocol).host`.

### 4.2 Credential Verifier Chain (`packages/client/connection/src/authentication.ts`)
- Providers execute sequentially in registration order (`ConnectionAuthentication.authenticate`).
- Returns first live (`!peer.signal.aborted`) `PeerScope`.
- If a provider throws, `failed = true` and iteration continues; if no provider accepts, returns `503` when any threw, else `401`.

### 4.3 Three Distinct Authentication Providers (Critical Parity Details)

| Provider | Package | Credential Key / Source | Cookie Name | Audience (`authority`) | Wire Token Format & HMAC Input | Attributes & Limits |
|---|---|---|---|---|---|---|
| **Token Auth** | `host/authentication-token` (`browser-auth.ts`) | `credentials` key `('client-connection', 'browser-session')` (32B random base64url, `version: 1`) + per-process 32B `launchToken` | `dsh-auth-<b64url(sha256(authority))>` (43-char digest) | `url.origin` if `https:`, **`url.host` (no scheme) if `http:`** | `v1.<b64url(json)>.<b64url(hmac)>` (browser) or `v2.<b64url(json)>.<b64url(hmac)>` (API peer with `id: PeerId`). **HMAC-SHA256 over `body` ONLY (excludes `v1.`/`v2.`)!** | `HttpOnly; SameSite=Strict; Path=/; Max-Age=<days*86400>` (+ `Secure` on TLS). Default `cookieMaxAgeDays = 30`. Retains newest 16 other `dsh-auth-*` cookies, expires older ones on minting to avoid Node 16 KiB header `431`. API v2 peer allows max 1 active `/api/remote.mux` WS (`409 Conflict` on second). |
| **Remote Auth** | `client/remote-connection` (`remote-auth.ts`, `host-route.ts`) | `credentials` key `('client-remote-connection', 'browser-session')` (32B random base64url, `version: 1`) | `dsh-remote-<b64url(sha256(authority))>` | **Always `url.origin`** (`http://...` or `https://...`) | `v1.<b64url(json)>.<b64url(hmac)>`. **HMAC-SHA256 over `"v1." + body` (INCLUDES version prefix)!** | Same cookie flags; duplicate cookie names in header rejected. QR login POST body: `text/plain`, exact 43-char base64url one-use ticket (`413` if >43B, `410` JSON `{ code: 'invalid-or-expired' }` if invalid/consumed, `204` + `Set-Cookie` on success). |
| **Desktop Auth** | `host/authentication-desktop` (`index.ts`) | In-memory 43-char base64url secret passed from Electron/Desktop parent IPC (`readSecret`) | `dsh-desktop-session` | N/A | Raw 43-char `/^[A-Za-z0-9_-]{43}$/` compared with `timingSafeEqual`. Duplicate cookie name in header rejected. | Never enters browser cookie jar; injected by desktop host bridge. |

> **Migration Risk (P0):** `BrowserAuth` signs `body` alone whereas `RemoteBrowserAuth` signs `v1.${body}`, and `BrowserAuth` uses `url.host` on HTTP while `RemoteBrowserAuth` always uses `url.origin`. Unifying these in Rust would silently invalidate all existing user browser cookies on upgrade.

---

## 5. SDK & ACP Surfaces

### 5.1 Harness SDK JSON-RPC 2.0 over Stdio (`packages/sdk/*` & `python/sdk/`)
- **Source:** `packages/sdk/protocol/src/types.ts`, `transport.ts`; `packages/sdk/server/src/index.ts`, `server.ts`; `python/sdk/src/deepseek_harness/client.py`.
- **Transport:** Newline-delimited JSON-RPC 2.0 over `stdin`/`stdout` (stdout strictly reserved for protocol frames; no stdout logger). Malformed lines are silently ignored. Outbound request IDs: `req_<32-hex-uuid>`. Unhandled method → `-32601`; handler error → `-32603`.
- **Readiness & Shutdown:** `initialize` awaits `ctx.get('loader')?.await()` before replying `{ serverInfo: { name: 'deepseek-harness-sdk-runtime', version } }`. `shutdown` flushes the response, disposes root fiber (flushing persistence), and exits `0`.
- **Client → Server Requests (`HarnessSdkRequestMap`):**
  - `initialize`: `{ cwd, provider, model, approvalRequests?, reasoningEffort?, maxTokens?, capabilities?: { userQuestions?: boolean } }` → `{ serverInfo: { name, version } }`
  - `session/prompt`: `{ sessionId, contentBlocks: (ContentBlock | SdkEncodedImageBlock)[], timeZone? }` → `{ messageId }`
  - `session/query`: `{ sessionId, contentBlocks, timeZone? }` → `{ kind: 'prompt', messageId } | { kind: 'command', execution: CommandExecution }`
  - `session/resume`: `{ sessionId, permissionMode? }` → `{}`
  - `session/wait`: `{ sessionId }` → `{}`
  - `session/working-directory/get`: `{ sessionId }` → `{ cwd }`
  - `session/working-directory/set`: `{ sessionId, path }` → `{ cwd }`
  - `shutdown`: `undefined` → `{}`
- **Server → Client Requests (`HarnessSdkClientRequestMap`, `HarnessSdkHostRequestMap`):**
  - `approval/request`: `{ sessionId, toolName, callId?, reason? }` → `{ outcome: 'allowed-once' | 'rejected' | 'cancelled' }`
  - `user-question/ask`: `{ requestId, sessionId, questions: AskUserQuestionItem[] }` → `AskUserQuestionAnswer | { cancelled: true }`
- **Server → Client Notifications (`HarnessSdkNotificationMap`):**
  - `session.event`: `{ sessionId, event: SessionEvent }` (emitted for EVERY session in runtime)
  - `session.status`: `{ sessionId, status: 'idle' | 'running' }`
  - `session.query.completed`: `{ sessionId, commandId, finalResponse, finishReason }`
  - `subagent.started`: `{ parentSessionId, childSessionId }`
  - `subagent.finished`: `{ provider, agentId, parentSessionId, childSessionId, status: 'ok' | 'error', stopReason, lastAssistantMessage? }`
  - `user-question.cancelled`: `{ requestId, sessionId }`
- **Python SDK Coupling (`python/sdk/src/deepseek_harness/client.py`):** Launches `dsh --profile sdk` (or configured `dsh_bin`), speaks exact NDJSON-RPC 2.0 over stdio, validates responses with Pydantic models (`models.py`), and enforces 1.0s graceful `shutdown` + stdin close + terminate/kill sequence.

### 5.2 Automation-Only ACP over Stdio (`packages/acp/acp/`)
- **Source:** `packages/acp/acp/src/index.ts`, `codec.ts`, `updates.ts`, `session.ts`, `content.ts`, `mcp.ts`, `model-control.ts`.
- **Protocol:** `@agentclientprotocol/sdk` NDJSON over stdio (`PROTOCOL_VERSION`).
- **`initialize` Response:** `agentInfo: { name: 'deepseek-harness-acp', version: '0.0.1' }`, `agentCapabilities: { mcpCapabilities: { http: true }, promptCapabilities: { image: <model-dependent>, audio: false, embeddedContext: false }, sessionCapabilities: { close: {}, list: {}, resume: {} } }`, `authMethods: []`.
- **Methods:** `initialize`, `authenticate` (no-op), `session/new` (flushes empty session durably), `session/resume` (rejects subagent sessions and `realpath`-mismatched `cwd`), `session/list` (paginated, default `sessionListPageSize = 100`, excludes active & subagent sessions, sorted `createdAt DESC, sessionId ASC`), `session/set_config_option`, `session/close`, `session/prompt`, `session/cancel`.
- **TurnEndReason → ACP `StopReason` Mapping (`codec.ts:14-35`):** `completed` → `end_turn`, `max-tokens` → `max_tokens`, `interrupted` → `cancelled`, `aborted` / `blocked` / `error` / unknown → `end_turn`.
- **Committed Session Events → ACP `session/update` (`updates.ts`):** `assistant/message` → `agent_thought_chunk` (reasoning blocks) + `agent_message_chunk` (other blocks) + optional `usage_update` (`used`, `size`); `tool/call` → `tool_call` (`status: 'in_progress'`, `kind: 'other'`, parsed or raw string `rawInput`); `tool/result` → `tool_call_update` (`status: 'completed' | 'failed'`).
- **Approvals:** Maps `approval/request` (after draining updates) to `session/request_permission` with two one-shot options: `allow-once` (`allow_once`) and `reject-once` (`reject_once`).

---

## 6. Config & Boot Semantics (`boot/app-boot`, `settings/settings`, `util/home-paths`)

### 6.1 Harness Home & Directory Layout (`packages/util/home-paths/src/index.ts`)
- **`DSH_HOME` Precedence:** explicit config `dshHome` > non-blank `$DSH_HOME` > `~/.dsh` (tilde `~`, `~/`, `~\` expanded).
- **`DSH_AGENTS_HOME` Precedence:** explicit > non-blank `$DSH_AGENTS_HOME` > `~/.agents`.
- **XDG-style Categories (`dshPath(category, ...)`):** `config`, `data`, `state`, `cache`, `backup` under `$DSH_HOME`. Existing top-level paths retained: `sessions/`, `profiles/`, `attachments/v1/`, `.credentials.yaml`, `.anonymous-user-id`.

### 6.2 `cordis.yml`, Overlays, `!!js`, and `.env` (`packages/boot/app-boot/src/index.ts`)
- **Snapshot Replay Swap:** When `DSH_SNAPSHOT === 'replay'`, `resolveConfigPath` swaps `cordis.ya?ml` basename to `cordis.snapshot.yml`.
- **YAML `!!js` Expressions:** Allowed ONLY under plugin `config` and entry `disabled` (never `!js`). Context exposes `ctx.dshHomePath` and `ctx.dshPath` for config expressions.
- **`.env` Bootstrap Guard:** `BOOTSTRAP_NAMES` (`PATH`, `HOME`, `USERPROFILE`, `SHELL`, `NODE_OPTIONS`, `NODE_PATH`, `NODE_EXTRA_CA_CERTS`, etc.) cannot be overwritten by discovered `.env` files.
- **Settings Forms (`packages/settings/settings/src/index.ts`):**
  - Optimistic concurrency via monotonic integer `revision`; mismatch throws `SettingsConflictError` (`code: 'SETTINGS_CONFLICT'`, `{ expected, actual }`).
  - Path-addressed mutations `SettingsPathOp` (`{ op: 'set', path, value } | { op: 'unset', path }`) preserve `role('secret')` fields that wire readers receive redacted.
  - Strict lossless JSON validation (`cloneJsonShaped`): rejects non-finite numbers, cycles, Dates/Maps/BigInts, and `undefined` array elements.

---

## 7. Session Log, Event Ordering & Persistence Schemas

### 7.1 Logical Session Schema & Event Ordering (`packages/core/session/src/types.ts`, `validation.ts`)
- **Current Format Version:** `SESSION_FORMAT_VERSION = 4` (single monotonic integer; finalized & released at V4 per `docs/session-format-status.md`, `evidenceTag: dsh-v0.2.0-rc.2`).
- **Branded Coordinates:**
  - `SessionId`: branded string (`Branded<'SessionId'>`).
  - `SessionSeq`: non-negative safe integer (`0, 1, 2, ...`; `-0` rejected).
  - `SessionLogOffset`: non-negative safe integer (prefix length / count; may equal event count).
  - `SessionSeqCursor`: `SessionSeq | -1`.
- **SessionHeader (immutable, outside event log):**
  - Required: `version: 4`, `id: SessionId`, `createdAt: number` (non-negative safe int ms), `isSeeded: boolean`.
  - Optional: `cwd?: string` (MUST be absolute path), `parentSession?: SessionId`, `origin?: 'subagent'`, `delegationDepth?: number` (defaults to `0` on storage), `agentPreset?: string`.
  - Explicitly forbidden/retired fields: `seedLength`, `sandboxMode`, `approvalPolicy` (must throw on read).
- **SessionEvent Envelope (strict 7-key whitelist in `validation.ts:94-110`):**
  - Required: `type: string`, `seq: SessionSeq` (strictly contiguous `0..N-1`), `time: number` (int Unix ms), `data: JsonValue` (non-undefined, lossless JSON).
  - Conditional on `SurfaceEventType` (`system/message`, `developer/message`, `user/message`, `assistant/message`, `tool/result`):
    - `surfaceOp: 'append' | { op: 'replace', startSeq: SessionSeq, endSeq: SessionSeq }` (REQUIRED on surface events, FORBIDDEN on non-surface events).
    - `sourceEventSeqs?: SessionSeq[]` (allowed on non-assistant surface events; FORBIDDEN on `assistant/message` and non-surface events; must include every shadowed surface node on `replace`).
  - Unknown-event safety: `ignorable?: true`. Absent means **REQUIRED** — a reader encountering an unrecognized `type` without `ignorable: true` MUST refuse to reconstruct the session.
  - Experimental plugin records: `type` matching `plugin:<seg>(/<seg>)*` (lowercase alnum start, `[a-z0-9._-]`).
- **Core `SessionEventMap` Members (13):** `turn/start`, `turn/end`, `step/start`, `step/end`, `user/message`, `developer/message`, `system/message`, `assistant/message` (embeds `stream: AssistantStreamRecord[]`, optional `usage`, optional `interrupted: true`), `assistant/attempt`, `tool/call`, `tool/result` (optional `error`, optional JSON `meta`), `request/header` (`reason: 'initial'|'resume'|'change'|'series'`, optional `startsSeries: true`), `request/context`, `session/end-seed` (`{ inherited?: true }`, last tagged marker defines fork-inherited prefix cut).

### 7.2 SQLite Session Persistence (`packages/session/session-persistence-sqlite/`)
- **Source:** `sqlite.ts`, `frame.ts`, `codec.ts`, `persistence.ts`, `lease.ts`.
- **Database Path:** `<sessionsRoot>/.segments/sessions.sqlite` (created `0600`, dir `0700`).
- **Routing Markers:** `<sessionsRoot>/.segments/<sha256(sessionId)>.json` containing strict `{ "id": "<sessionId>", "database": "<absPath>" }`. Refuses to create/open DB if routing records exist while DB is missing (`SESSION_STORAGE_MISSING`), or if marker points to a different DB path (`SESSION_STORAGE_IDENTITY`).
- **SQLite Pragmas & Identity:**
  - `PRAGMA application_id = 0x44535043` (`"DSPC"`), `PRAGMA user_version = 1` (`SCHEMA_VERSION = 1`). Mismatch or non-empty DB with `version=0, app_id=0` throws `SESSION_STORAGE_FORMAT` (never resets).
  - `PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL; PRAGMA journal_mode = WAL;` (WAL upgrade retries `SQLITE_BUSY` up to `BUSY_TIMEOUT_MS = 5000`).
- **Exact DDL (`sqlite.ts:288-329`):**
  - `segments (segment_uuid TEXT PRIMARY KEY, parent_segment_uuid TEXT REFERENCES segments(segment_uuid), parent_end_seq INTEGER, base_seq INTEGER NOT NULL CHECK(base_seq >= 0), CHECK(...)) STRICT`
  - `traces (trace_uuid TEXT PRIMARY KEY, header TEXT NOT NULL, tail_segment_uuid TEXT NOT NULL REFERENCES segments(segment_uuid), inherited_count INTEGER NOT NULL CHECK(inherited_count >= 0)) STRICT` + `UNIQUE INDEX exclusive_trace_head ON traces(tail_segment_uuid)`
  - `frames (segment_uuid TEXT NOT NULL REFERENCES segments(segment_uuid), start_seq INTEGER NOT NULL CHECK(start_seq >= 0), end_seq INTEGER NOT NULL CHECK(end_seq > start_seq), codec INTEGER NOT NULL CHECK(codec IN (0, 1)), payload BLOB NOT NULL, PRIMARY KEY(segment_uuid, start_seq)) STRICT`
  - `segment_ancestors (segment_uuid TEXT NOT NULL, ancestor_uuid TEXT NOT NULL, end_seq INTEGER NOT NULL CHECK(end_seq >= 0), PRIMARY KEY(segment_uuid, ancestor_uuid), CHECK(segment_uuid != ancestor_uuid)) STRICT, WITHOUT ROWID`
  - **Immutability Triggers:** `frames_no_update`, `frames_no_delete`, `segments_no_reparent`, `ancestors_no_update`, `ancestors_no_delete`, plus `segments_index_ancestors` (`AFTER INSERT ON segments`).
- **Frame Encoding (`frame.ts`):**
  - `FRAME_CODEC_UTF8 = 0`: `\n`-joined event JSON lines.
  - `FRAME_CODEC_ZSTD = 1`: Single Zstd frame (level 3) of `\n`-joined event JSON lines; stored as codec 1 ONLY if compressed length < UTF-8 length, else codec 0.
  - Default `frameEvents = 64`, `LIVE_WRITE_BATCH_MAX_DELAY_MS = 200`, `LIVE_WRITE_BATCH_MAX_EVENTS = 256`, `COMMIT_GROUP_MAX_EVENTS = 1024`.

### 7.3 JSONL Session Persistence & Write Leases (`packages/session/session-persistence-jsonl/`)
- **Source:** `format.ts`, `generation.ts`, `lease.ts`, `packages/session/session-format/src/filename.ts`.
- **Directory Layout:** `<sessionsRoot>/<projectDir>/<encodeSegment(sessionId)>/`
  - `projectDir`: `_no-cwd` when `cwd` absent; else `--<slug[0..251]>--` where `/`, `\`, `:` collapse to `-` and unsafe UTF-16 code units become `~XXXX` (4-hex uppercase).
  - `encodeSegment(id)`: injective over all UTF-16 strings; `.` → `~002E`, `..` → `~002E~002E`; `[A-Za-z0-9._-]` (excluding `~`) stay literal; all other code units → `~XXXX`.
- **Immutable Generation Filenames:**
  - v0: `session.jsonl` or `session.jsonl.zstd`
  - vN (N ≥ 1): `session.v<N>.jsonl` or `session.v<N>.jsonl.zstd` (regex `/^session(?:\.v([1-9][0-9]*))?\.jsonl$/u`).
  - Line 1: `{ type: 'session', version: 4, id, createdAt, isSeeded, delegationDepth, cwd?, parentSession?, origin?, agentPreset? }`.
  - Lines 2+: one JSON event per line. Zstd uses `ZSTD_c_checksumFlag = 1`.
  - Torn-tail recovery: final incomplete line (without `\n`) ignored in `'recoverable'` mode; foreign version refused BEFORE shape validation (`SessionFormatUnsupportedError`).
- **Cross-Process Write Lease (`lease.ts`):**
  - POSIX: non-blocking `flock(2)` on `<sessionDir>/session.lock` + inode/dev verification (`stat` loop up to 3 attempts) to defeat unlink-recreate races. Lock file is never unlinked on release.
  - Windows: named kernel semaphore derived from `session.lock` path (no file handle lock). Contention (`EAGAIN`/`EWOULDBLOCK`/`EBUSY`) → `SessionAlreadyOwnedError`.

### 7.4 Session Query FTS5 Index (`packages/session-query/session-query-sqlite/src/schema.ts`)
- **Identity:** `SESSION_QUERY_SQLITE_APPLICATION_ID = 0x44534851` (`"DSHQ"`), `SESSION_QUERY_SQLITE_SCHEMA_VERSION = 8`.
- **Disposable Derived Reset:** On `application_id` match + `user_version !== 8`, verifies all user tables belong to `DERIVED_USER_TABLES` (refuses foreign tables), then drops and rebuilds. Refuses foreign `application_id` or non-empty `application_id = 0` DBs.
- **Tables:** `search_state`, `persisted_sessions`, `persisted_docs USING fts5(text, session_id UNINDEXED, seq UNINDEXED, type UNINDEXED, time UNINDEXED, surface UNINDEXED, codepoint_length UNINDEXED, tokenize = 'unicode61')`, plus connection-local `TEMP TABLE live_sessions` and `temp.live_docs` FTS5.

### 7.5 Domain KV Storage (`packages/storage/storage-{sqlite,json}/`)
- **SQLite Backend (`storage-sqlite/src/schema.ts`):**
  - `STORAGE_SQLITE_SCHEMA_VERSION = 1` (`PRAGMA user_version`, stamped LAST after DDL; non-0 mismatch throws `StorageError('version-mismatch')`).
  - `PRAGMA foreign_keys = ON`, `journal_mode` in `'wal' | 'delete' | 'truncate' | 'persist'`.
  - Tables: `units (name TEXT PRIMARY KEY, version INTEGER NOT NULL) STRICT`, `unit_globals (unit TEXT PRIMARY KEY REFERENCES units(name), value TEXT NOT NULL) STRICT`, plus per-table `u_<unit>_<table>`.
- **JSON Backend (`storage-json/src/format.ts`):**
  - `single` layout: `{ "unit": { "name": "<name>", "version": <ver> }, "global": <val|null>, "tables": { "<table>": { "<key>": <val> } } }\n` (pretty-printed 2 spaces). Version mismatch rejects whole unit.
  - `per-record` layout: `global.json` and `<table>/<key>.json`, each `{ "version": <ver>, "record": <val> }\n`. Malformed or unaccepted-version record reads as absent (does not brick unit).

### 7.6 Projection Cache (`packages/session/session-projection-cache/src/spec.ts`)
- Domain `session_projcache`, `version: 7`, `compatibleVersions: [3, 4, 5, 6]`, `layout: 'per-record'`, `invalidRecords: 'backup-and-skip'` (moves corrupt records to `<key>.json.bak.<stamp>`).
- Record: `{ identity: { formatVersion?, createdAt, cwd?, isSeeded?, inheritedEventCount? }, rows: Record<string, { ver, seq: SessionSeq | -1, val: JsonValue }> }`.

---

## 8. Attachments, Spill, Workspace, Credentials & Identity Storage

### 8.1 Local Content-Addressed Attachments (`packages/attachment/attachment-local/`)
- **Root:** `$DSH_HOME/attachments/v1` (owner-private).
- **ID Format:** `sha256:<64-lowercase-hex>` (`/^sha256:([a-f0-9]{64})$/`).
- **Paths:**
  - Normalized images: `<root>/objects/<sha[0..2]>/<sha>` (`store.ts:50-53`).
  - Verbatim files: canonical `<root>/file-objects/<sha[0..2]>/<sha>` hardlinked to `<root>/files/<sha[0..2]>/<sha>/<fileLeafName>` (`file-store.ts:77-85`).
  - `fileLeafName` strips both `/` and `\`, control chars, Windows reserved chars `[<>:"|?*]`, trailing dots/spaces, prefixes Windows device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`) with `_`, truncates to 255 UTF-8 bytes, defaults empty/`.`/`..` to `'file'`.
- **Default Limits:** `maxImageBytes = 50 MiB`, `maxImagesPerMessage = 20`, `maxMessageImageBytes = 200 MiB`, `maxImagePixels = 64_000_000`, `maxImageDimension = 65_535`, `normalizedImageMaxPixels = 2048*2048`, `normalizedImageMaxDimension = 8192`, `normalizedImageMaxBytes = 4 MiB`, `imageCompressionConcurrency = 2` (max 8).
- **Durability:** POSIX fsyncs publication directory after atomic link/publish.

### 8.2 Local Spill Storage (`packages/spill/spill-local/`)
- **Root:** Configured `root` or private `0700` per-process `<tmpdir>/dsh-spill-*`.
- **Files:** `<root>/session-<hash>/<unpredictable-name>`, exclusive `0600` writes, symlink-safe.
- **Cleanup:** One-shot background startup sweep (`cleanupPeriodDays = 30`, `0` disables); prunes files with `mtime < now - days`, prunes empty session dirs, skips roots writable by other POSIX users; awaited on fiber disposal.

### 8.3 Workspace Registry (`packages/workspace/workspace/src/spec.ts`)
- Domain `workspace`, `version: 2`, table `workspaces` (`WorkspaceId → { path (realpath), title, sessionIds[], createdAt (ISO-8601), updatedAt (ISO-8601) }`), global singleton `{ initialized, defaultWorkspaceId?, workspaceIds[], archivedSessionIds[] (default []), pinnedSessionIds[] (default []), pendingMutation?: { operation: 'create' | 'delete', workspaceId } }`.
- Archiving and pinning are mutually exclusive; archiving preserves `sessionIds` slot order.

### 8.4 Local Credentials (`packages/credentials/credentials-local/src/index.ts`)
- **Path:** `$DSH_HOME/.credentials.yaml` (override `path` or `dshHome`).
- **Precedence:** `$DSH_HOME/.credentials.yaml` > inherited process env > `<invocation cwd>/.env` > `$DSH_HOME/.env`.
- **Security & Locking:** POSIX refuses file if `(mode & 0o077) !== 0` (must be `0600`). Atomic write under cross-process lock (`DOCUMENT_LOCK_WAIT_MS = 30_000` ms) preserving YAML comments/formatting. YAML error messages MUST NOT quote offending lines (secret leakage prevention). Chokidar watch debounce `100` ms.

### 8.5 Anonymous User ID (`packages/identity/anonymous-user-id/src/index.ts`)
- **Path:** `$DSH_HOME/.anonymous-user-id` — bare UUID v4 line (`<uuid>\n`), exclusive create (`wx`) with reread on `EEXIST`, best-effort fallback to in-memory UUID on read-only home.

---

## 9. Versioning & Compatibility Matrix

| Artifact / Protocol | Authority Constant & File | Current Value | Upgrade / Compatibility Policy |
|---|---|---|---|
| Session Log Format | `SESSION_FORMAT_VERSION` (`packages/core/session/src/types.ts:90`) | `4` (finalized & released at `dsh-v0.2.0-rc.2`) | Immutable generations (`v0→v1→v2→v3→v4` adjacent chain in `packages/session/session-format-*`); never overwrite predecessors; refuse unknown versions before shape checks; unknown events require `ignorable: true`. |
| SQLite Session DB | `SCHEMA_VERSION` / `APPLICATION_ID` (`packages/session/session-persistence-sqlite/src/sqlite.ts:32-33`) | `1` / `0x44535043` (`DSPC`) | Strict refuse on mismatch (`SESSION_STORAGE_FORMAT`), never reset. |
| SQLite Search Index | `SESSION_QUERY_SQLITE_SCHEMA_VERSION` / `APPLICATION_ID` (`packages/session-query/session-query-sqlite/src/schema.ts:8,11`) | `8` / `0x44534851` (`DSHQ`) | Disposable derived index: drops & rebuilds known tables on version mismatch; refuses foreign `application_id` or unknown tables. |
| SQLite KV Storage | `STORAGE_SQLITE_SCHEMA_VERSION` (`packages/storage/storage-sqlite/src/schema.ts:20`) | `1` | Strict refuse on non-0 mismatch (`StorageError('version-mismatch')`). |
| Workspace Domain | `workspaceDomainSpec.version` (`packages/workspace/workspace/src/spec.ts:78`) | `2` | `archivedSessionIds` and `pinnedSessionIds` default to `[]` for backwards compatibility. |
| Projection Cache Domain | `projectionCacheDomainSpec.version` (`packages/session/session-projection-cache/src/spec.ts:102-103`) | `7` (compat `[3,4,5,6]`) | Per-record version check + `identity.formatVersion` check + `backup-and-skip` on invalid records. |
| Attachment Store | Root subdir (`packages/attachment/attachment-local/src/store.ts:46`) | `attachments/v1` | Content-addressed immutable objects; SHA-256 hex digest. |
| Token & Remote Cookies | `COOKIE_PAYLOAD_VERSION` (`browser-auth.ts:31`), `VERSION` (`remote-auth.ts:11`) | Token `v1`/`v2`; Remote `v1` | Signed with persisted 32B secret (`STORED_SECRET_VERSION = 1`). |
| SDK Protocol | `serverInfo.name` (`packages/sdk/protocol/src/types.ts:6`) | `deepseek-harness-sdk-runtime` | NDJSON-RPC 2.0 over stdio; no protocol version negotiation header (methods/notifications are additive). |
| ACP Protocol | `PROTOCOL_VERSION` (`packages/acp/acp/src/index.ts:184`) | `@agentclientprotocol/sdk` constant | Single-version agent; returns its supported `PROTOCOL_VERSION`. |

---

## 10. Top Rust Migration Risks & Parity Traps

1. **Auth Cookie HMAC & Audience Divergence (P0):** `BrowserAuth` (`dsh-auth-*`) computes HMAC-SHA256 over `body` alone and uses `url.host` (no scheme) on HTTP, whereas `RemoteBrowserAuth` (`dsh-remote-*`) computes HMAC-SHA256 over `"v1." + body` and always uses `url.origin`. Rust MUST preserve both algorithms identically to avoid breaking existing `$DSH_HOME/.credentials.yaml` sessions.
2. **UTF-16 Code-Unit Path Encoding (`encodeSegment` / `projectKey`) (P0):** `session-persistence-jsonl/src/format.ts:199-245` escapes non-ASCII characters by UTF-16 code units (`~XXXX`), NOT UTF-8 bytes or Unicode scalar values. A Rust implementation iterating `char` or UTF-8 bytes will produce different session directory names for non-BMP characters (e.g. emoji) and fail to find existing JSONL sessions.
3. **SQLite `PRAGMA` Identity, Strict Triggers, and Routing Markers (P0):** Rust (`rusqlite`/`sqlx`) MUST check `application_id` (`0x44535043` / `0x44534851`) and `user_version` inside a transaction before mutating pragmas/DDL, preserve all 6 immutability/ancestry triggers on `sessions.sqlite`, enforce `.segments/<sha256(id)>.json` routing marker checks (`SESSION_STORAGE_MISSING` / `SESSION_STORAGE_IDENTITY`), and implement the `ZSTD` size-comparison fallback (`codec = 0` when compressed ≥ raw).
4. **POSIX `flock(2)` Inode Verification & Windows Kernel Semaphore Parity (P0):** Holding a SQLite connection lock is NOT sufficient; cross-process exclusion relies on `session.lock` (`flock` + `ino`/`dev` stat verification on POSIX; named kernel semaphore on Windows without locking the file handle).
5. **Exact-Key Wire Validation & `rpcId` / Multipart Binary Framing (P1):** Both `/api` RPC (`client-request`/`server-response`, `bytes-N` + `metadata` FormData multipart) and `/api/remote.mux` WS frames (`open`/`item`/`end`/`cancel`) reject unknown extra keys and non-lossless JSON values. Using `serde` without `#[serde(deny_unknown_fields)]` will silently relax protocol invariants.
6. **DNS-Rebinding Host/Origin Fence & Wildcard Bind Refusal (P1):** `host/webserver` refuses `0.0.0.0` / `::` / `::ffff:0.0.0.0` at startup, normalizes mixed IPv6 dotted-quads (`::0.0.0.1` → `::1`), and `api-request-trust` enforces Host + `Sec-Fetch-Site: cross-site` + Origin authority equality on EVERY request including anonymous routes and WS upgrades.
7. **Historical V0–V3 → V4 Adjacent Migration Chain (P1):** `gpui-rust-rewrite` must either port the full immutable V0→V1→V2→V3→V4 codecs (`packages/session/session-format-v*-to-v*`) or explicitly gate legacy JSONL sessions; skipping this breaks existing user histories from pre-V4 releases.
8. **`cordis.yml` `!!js` Evaluation & `dsh-settings` Secret-Preserving Path Patching (P1):** Shipped profiles use `!!js` expressions in YAML (`ctx.dshHomePath`, `ctx.dshPath`); Rust config loading must either support the exact `!!js` expression subset used in shipped profiles/user overlays or provide a deterministic evaluator, and `settings` writes must preserve redacted secrets via path ops + optimistic `revision` checks.
9. **SDK/ACP Stdio Cleanliness & Shutdown Sequencing (P2):** Both `dsh --profile sdk` and `dsh --profile acp` reserve `stdout` strictly for NDJSON-RPC 2.0 frames (all logs to `stderr`) and require `initialize` to await full plugin/loader settlement and `shutdown` to flush the reply before disposing persistence and exiting `0`. Python SDK (`python/sdk/`) tests act as an immediate black-box oracle against the Rust binary.
