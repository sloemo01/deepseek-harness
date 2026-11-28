# Unit `u004a` — `dsh-account-deepseek-auth`

Rust migration of `packages/account/deepseek-auth/src/index.ts` and `packages/account/deepseek-auth/src/types.ts`
(the whole assigned input of this unit).

## Implemented behavior

- **Kind ordering by billing and route** (`DeepSeekAuth::order`): explicit billing yields exactly that kind;
  `auto` follows the connected route's kind — account route falls back to the API key, an api-key route uses only
  the key, and any unconnected route or operation outside a conversation tries `api-key` then `account`.
- **Connection precedence** (`connection_of`): the request's own connection, then the connected model-route
  plugin's settings reader, then the unconnected default — `https://api.deepseek.com` for the API key, and for the
  account sign-in the `DEEPSEEK_BASE_URL` launch-environment value when it is a nonempty credential-free HTTP(S)
  URL, otherwise the official API. A malformed `DEEPSEEK_BASE_URL` is a `deployment` failure; a failing connected
  settings reader or an unparsable `baseURL` is a `connection` failure, exactly mirroring the oracle's
  `DeploymentError` distinction.
- **Destination binding** (`bind_endpoint`): a `path` destination is appended to the deployment's *origin*; an
  absolute `url` destination is served only when its origin matches the deployment's and it embeds no
  username/password, and is otherwise skipped silently (the kind is not a candidate). URL parse failures are
  `connection` failures.
- **API key release**: read per request under the connection's reference (default `DEEPSEEK_API_KEY`); trimmed and
  validated against printable ASCII (`normalize_api_key`, mirroring the credentials oracle byte-for-byte);
  rejection diagnostics match the oracle's strings verbatim, with `owner` defaulting to the request consumer.
  Headers follow `apiKeyHeaders` (default `authorization` as `Bearer <key>`; `x-api-key` as the bare key) in the
  order the request named them.
- **Account release**: passthrough of the account service's headers, revocation signal, and token-rejection
  callback; absent when no account service is mounted.
- **`authorize`**: first candidate with a credential wins; an unresolved kind stops the operation with
  `UNRESOLVED_CONNECTION` and the oracle's message format; duplicate `connect` fails with
  `DUPLICATE_CONNECTION`; unusable keys fail with `INVALID_CREDENTIAL`. Store failures propagate untyped
  (`AuthorizeFailure::Store`); signal cancellation surfaces as `AuthorizeFailure::Aborted` (the oracle's
  `AbortError`).
- **`connect`/`route_kind`**: insertion-ordered connection registry mirroring the oracle's `Map` iteration;
  disposal through `ConnectionGuard` (drop or explicit `dispose()`).

## Integration points (facades in `facades.rs`)

| Facade | Owning crate / unit | Contract |
| --- | --- | --- |
| `CredentialRefResolver` | `dsh-credentials` (`u007`) | Mirror `resolveCredentialRef`/`credentialRefConfigured`: mounted credentials service first, launch environment otherwise; empty value counts as absent; store failures propagate. |
| `LaunchEnvironment` | `dsh-launch-environment` | `snapshot.get(name)?.value`; only `DEEPSEEK_BASE_URL` is read. |
| `AccountCredentialProvider` | `dsh-account-deepseek-account` | `resolveRequestCredential(endpoint)`; the service is optional, injected as `Option` (see `DeepSeekAuth::set_account`). Its `revoked` AbortSignal maps to `tokio_util::sync::CancellationToken`. |
| `normalize_api_key` | `dsh-credentials` (`u007`) | Local byte-identical copy of `normalizeApiKey`; replace with the canonical import when the credentials crate lands. |

The TypeScript `AbortSignal` parameters map to `tokio_util::sync::CancellationToken` throughout; `reject()`
callbacks map to `Arc<dyn Fn() -> BoxedVoidFuture>`.

## Wiring

The generated `src/units/mod.rs` is owned by the migration scaffold; integration adds `pub mod u004a;` there.
