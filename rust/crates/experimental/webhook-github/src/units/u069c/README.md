# Unit `u069c` — `dsh-experimental-webhook-github`

Rust migration of the complete assigned input from `packages/experimental/webhook-github`:

- `src/body.ts`
- `src/handler.ts`
- `src/index.ts`
- `src/types.ts`
- `examples/github-review/github-ready-review-rule.mjs`

## Implemented behavior

- **Bounded body intake** (`body.rs`): decimal Content-Length grammar `0|[1-9]\d*`, unsafe or
  oversized declared lengths, first-byte streaming overrun detection, transport resume on overflow,
  abort normalization, complete-EOF checking, and fatal UTF-8 decoding. Response texts match the
  oracle exactly.
- **HTTP ingress** (`handler.rs`): `POST`-only handling with `allow: POST`, exact
  `application/json` media-type rules including one optional `charset=utf-8` parameter, duplicate
  required-header rejection, body intake before signature-header validation, per-request credential
  resolution (so rotation is immediate), Octokit-compatible `sha256=<lowercase hex HMAC>` verification,
  payload parsing after verification, fire-and-forget dispatch, 202 empty success responses, and the
  oracle's exact plain-text refusal messages. Diagnostics are fixed strings and never contain the
  payload, signature, or secret.
- **JavaScript JSON semantics** (`json.rs`): numeric lexemes are rounded as IEEE-754 doubles like
  `JSON.parse` (not preserved as arbitrary-precision integers); non-finite results and negative zero
  are rejected as non-lossless. Object insertion order is preserved through `serde_json`'s
  `preserve_order` feature. Compact serialization and template-string conversion use ECMAScript
  number formatting through `ryu-js`.
- **Plugin configuration and route construction** (`plugin.rs`): exact source/path validation,
  credential-reference grammar, `maxBodyBytes` bounds, plugin constants `webhook-github` and
  `['webServer', 'webhookRuntime', 'credentials']`, and one anonymous exact route whose removal is
  represented by the returned disposer.
- **Ready-for-review example** (`review_rule.rs`): source/event/action/repository filters in oracle
  order, cancellation check before `pull_request` validation, exact error text, fixed-order metadata
  projection with JavaScript `undefined`-property omission, exact title and prompt copy, and no
  mutation of repository or GitHub state.

## Integration points

| Facade / local type | Owning crate / unit | Contract |
| --- | --- | --- |
| `WebhookBodyReader` | `dsh-host-webserver` (`u007c`) | Raw transport chunks; `resume()` is Node `request.resume()`; `complete()` distinguishes framed EOF from an aborted request. |
| `GitHubCredentialResolver` | `dsh-credentials` (`u007`) | Resolve a reference once per request; empty/missing values are unavailable; store failures propagate. |
| `GitHubWebhookDispatcher` | `dsh-experimental-webhook` (`u070a`) | Synchronous fire-and-forget `dispatch`; snapshot/freeze/rule startup belong to the runtime. |
| `WebhookWarnLogger` | Cordis logger integration | Emit fixed non-sensitive warning strings. |
| `WebRouteRegistrar` | `dsh-host-webserver` (`u007c`) | Register one exact anonymous route synchronously and return its effect disposer. |
| `WebhookRuleRegistrar` | `dsh-experimental-webhook` (`u070a`) | Register the concrete ready-review rule and return its awaitable abort-and-drain disposer. |
| `GitHubAbortSignal` | `dsh-experimental-webhook` (`u070a`) | Registration cancellation token read by the example rule. |
| `WebhookSourceId`, `WebhookDeliveryId`, `WebhookRuleId`, `WebhookSessionRequest` | `dsh-experimental-webhook` (`u070a`) | Local narrow equivalents until the canonical cross-lane types land. |
| `CredentialRef` | `dsh-credentials` (`u007`) | Local grammar-preserving equivalent until the canonical brand lands. |

## Representation note

Rust `String` cannot represent ECMAScript's lone UTF-16 surrogate code units. This implementation
rejects those strings as non-lossless rather than silently changing bytes covered by the GitHub
signature. All Unicode scalar strings, including supplementary characters and escaped surrogate
pairs, round-trip exactly.

## Asset and locale inventory

The package inventory contains only plugin-marketplace metadata translations (`locale/*.json`) and
documentation/example YAML. There are no runtime UI strings, icons, fonts, themes, images, client
CSS, or JSX/GPUI render trees in this unit; `components.generated.jsxmap` is empty. The stable HTTP
messages and example prompt copy are implemented verbatim in Rust.

The generated `src/units/mod.rs` already declares `pub mod u069c;`.
