# Native Account client

`u152c` owns Account client orchestration and the desktop onboarding state
controller. The workspace scaffold declares `units::u152c`; application
composition still needs to mount the feature and provide the adapters below.

## Account

Create one GPUI `AccountRuntime` for the client. Observe its snapshot for the
account section, sidebar, sign-in dialogs, quota notices and onboarding.
Subscribe to `AccountChanged` for the account-UI extension event. A slot
adapter mounts `settings.launcher`, `settings.notice`,
`settings.models.sign-in` and the `ACCOUNT_QUOTA` projection of
`shell.quota-notice` only for the current `account/watch` grant. Mount
`settings.section` with ID `account`, order −10, and localized `nav` only
while the section is visible. The notice slot owns a root single contribution
at `settings.launcher.notifications` and routes its open action to Account.

The access adapter calls `grant_access`, then dispatches watch frames with
their carrier generation and acceptance callback. Cancel the watch on
revocation; call `revoke_access` before admitting a later grant. Terminal
stream/carrier failures call `stream_failed`. Implement `AccountTransport`
with the authenticated remotes, not direct Platform requests. The image
adapter fetches and decodes without credentials or a Referer, shares one image
across both views, and supplies load identity for rendered failures. Desktop
authorization is started by the Host; the optional browser-compatibility
route uses a shell-owned no-opener blank tab or the copy-link fallback.
The shell supplies the build version and device/screen facts. Keep the
accepted contact config HTTPS-only. Subscribe dialogs to
`deepseek-account/session-expired` and `deepseek-account/model-sign-in-required`
via the same admitted Host transport.

Mount one `account.platform-page` in `shell.overlay` if the platform unit
can provide the page. Use `PlatformPages` for account, quota and onboarding
claims. A superseded claim never refreshes; only `Returned` from TopUp calls
`returned_from_top_up`, with onboarding selecting the narrow reread. Usage
and top-up are Host-provided endpoints; browser fallback opens the supplied
link externally. For the native overlay, use `OverlayInert` before sending
focus to the modal; background key/pointer and caption-menu dispatch must
honor it. The Platform page renderer itself (including browser-equivalent
navigation and its back/caption controls) is not included in this unit.

## Desktop onboarding

Mount `desktop-onboarding` in `shell.overlay` only for Desktop, not gated by
the account watch grant. Keep the settings describe/form and safe account
snapshots subscribed. Dispatch controller effects asynchronously in order:

| Effect | Adapter contract |
| --- | --- |
| `ReadApiKeyPresence` | Call the native welcome boolean-only credential discovery; do not transport or expose a key. Invalidate on credential reference, LLM adapter or settings describe change. |
| `EnsureSettings` | Refresh the failed settings describe and return the resulting progress projection. |
| `SaveChat` | One revision-checked path mutation for `transcriptView` and `performanceUsage` in `ui-chat`, returning acceptance and both confirmed values. |
| `SetDeveloperTools` | Use the shared Coding Tools preference (`ui-settings.enabled`). |
| `SaveProgress` | Persist all seven `ui-settings-account` fields in one revision-checked mutation, including nulls; return acceptance and normalized current value. |

Deliver resolutions by their effect IDs and return request settlements to
the calling view. A missing API-key result represents unavailable native
credential metadata, not an invitation to fall back to secret reads.
Use the eight exact locale dictionaries, the brand fonts in `DshAssets`
and the native localized illustration selector. The adjacent onboarding
presentation unit owns the step geometry, navigation, confirmation dialogs,
180 ms exit fade, reduced motion, focus, 960 px minimum-width lease and drag
regions. This unit has not been visually verified in the assembled app.

Balance formatting accepts decimal and exponent input without losing fraction
precision. Pass the system/runtime number locale's integer-grouping formatter
to `format_balance_with` when it differs from the English default.
