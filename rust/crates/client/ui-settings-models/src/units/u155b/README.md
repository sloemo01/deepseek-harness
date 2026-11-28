# Models settings unit u155b

The Settings shell supplies the locale catalog and theme through `dsh-ui-prelude` and owns the lifetime of cards and dialogs.

- Existing provider editors mount `DeepSeekModelsEditor` with the current model drafts and adapter capabilities. On `CatalogChange::Changed`, read the editor's models for provider-level validation and submission. Keep the same entity for local edits and reorder operations; replace the models when adopting a fresh authoritative list.
- Mount `RetryPolicyEditor` with the ordered `retryPolicy` schema, the composition layer's value, and the user layer's draft. Implement `RetrySchemaValidator` with the Settings schema service; retain the full schema node in `RetryNode::source`. Read the draft on `RetryPolicyChanged`; `None` means unset. Use `failure` to gate Apply and display its diagnostic outside a closed parent disclosure.
- `CustomProviderCard` needs the latest route list, namespace revision, protocol choices, connection/write flags, and a `CustomProviderHost` adapter. Wire it to the native URL validation, conditional Settings write, credential storage, Host discovery, and ranked model search. A credential failure after a committed settings write does not undo the created profile.
- Forward the joint Models and credential snapshots to `DeepSeekOnboardingDialog`. `CredentialOnboardingHost` owns snapshot reload, credential writes/removal, and the sign-in choice. Give `WelcomeNotice` the General Settings snapshot and implement `WelcomeNoticeHost` with the versioned acknowledgment write. Mount these overlays at the shell layer rather than inside the Settings scroll viewport.
- Only pass the Host's masked credential preview to `ApiKeyField`. Its text draft is write-only; the preview and the unsaved draft are separate.
