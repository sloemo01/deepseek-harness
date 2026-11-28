//! Exact stylesheet text owned by the Remote connection client feature.
//!
//! GPUI adapters consume the measurements and state colors rather than evaluating CSS;
//! retaining the oracle text here gives integrators a byte-exact parity artifact and
//! keeps every geometry/state token auditable beside the ported presentation.

/// `PairingRequests.module.css` verbatim.
pub const PAIRING_REQUESTS_CSS: &str = r####".section {
  font-size: 13px;
  line-height: 20px;
}

.sourceIp,
.error {
  margin: 0;
}

.label,
.sourceIp {
  color: var(--dsw-alias-label-secondary);
}

.error {
  color: var(--dsw-alias-state-error-primary);
}

.request {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
  padding: 12px;
  border: 0.5px solid var(--dsw-alias-border-l2);
  border-radius: var(--dsw-radius-md);
}

.details {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
}

.identity {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  min-width: 0;
}

.code {
  font-family: var(--ds-font-family-code);
  font-size: 16px;
  line-height: 24px;
  letter-spacing: 2px;
  font-variant-numeric: tabular-nums;
}

.sourceIp {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 8px;
  overflow-wrap: anywhere;
}

.notice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}

.actions {
  flex: none;
}

.empty {
  display: flex;
  justify-content: center;
  padding: 16px;
}

@container (max-width: 480px) {
  .request {
    flex-direction: column;
    align-items: stretch;
  }
}
"####;

/// `RemoteConnectionSection.module.css` verbatim.
pub const REMOTE_CONNECTION_SECTION_CSS: &str = r####".settings,
.section {
  display: flex;
  flex-direction: column;
  gap: 16px;
  width: 100%;
  max-width: 720px;
  min-width: 0;
  color: var(--dsw-alias-label-primary);
}

.section {
  container-type: inline-size;
  gap: 12px;
}

.header {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.cardHeader {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 12px;
  min-width: 0;
}

.methodTitle {
  margin: 0;
  font-size: 14px;
  line-height: 22px;
  font-weight: 500;
}

.title {
  margin: 0;
  font-size: 16px;
  line-height: 24px;
  font-weight: 500;
  color: var(--dsw-alias-label-primary);
}

.intro {
  margin: 0;
  font-size: 14px;
  line-height: 22px;
  color: var(--dsw-alias-label-tertiary);
}

.section > .intro + .card {
  margin-block-start: 12px;
}

.description,
.qrDetails,
.notice,
.warning,
.error {
  margin: 0;
  font-size: 13px;
  line-height: 20px;
  overflow-wrap: anywhere;
}

.description,
.qrDetails {
  color: var(--dsw-alias-label-secondary);
}

.card {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-width: 0;
  box-sizing: border-box;
  padding: 16px;
  border: 0.5px solid var(--dsw-alias-settings-card-stroke);
  border-radius: var(--dsw-radius-xl);
  background: var(--dsw-alias-settings-card-fill);
}

.cardBody {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-width: 0;
}

.symbol {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 240px;
  max-width: 100%;
  aspect-ratio: 1 / 1;
  margin-inline: auto;
}

.qr {
  display: block;
  width: 100%;
  height: auto;
  aspect-ratio: 1 / 1;
  border-radius: var(--dsw-radius-md);
}

.field {
  display: flex;
  flex-direction: column;
  min-width: 0;
  gap: 12px;
}

.placeholder {
  /* Reserve the countdown and warning height while replacing the QR. */
  visibility: hidden;
}

.cardActions {
  display: flex;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 8px;
  max-width: 100%;
  margin-inline-start: auto;
}

.cardActions > button,
.linkRow > button,
.actions > button {
  flex: none;
  white-space: nowrap;
}

.linkRow {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

.linkPreview {
  display: flex;
  align-items: center;
  flex: 1;
  box-sizing: border-box;
  height: 28px;
  min-width: 0;
  overflow: hidden;
  padding: 0 10px;
  border: 0.5px solid var(--dsw-alias-border-l2);
  border-radius: var(--dsw-radius-sm);
}

.linkUrl {
  display: block;
  width: 100%;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  font-size: 13px;
  line-height: 20px;
  mask-image: linear-gradient(to right, var(--dsw-alias-label-primary) 55%, transparent 98%);
}

.qrDetails {
  display: flex;
  justify-content: center;
  width: 100%;
  margin-block-end: 16px;
}

.countdown {
  flex: none;
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.caution {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 12px;
  border: 0.5px solid color-mix(in srgb, var(--dsw-alias-state-warn-primary) 40%, transparent);
  border-radius: var(--dsw-radius-lg);
  background: var(--dsw-alias-state-warn-tertiary);
}

.cautionIcon {
  display: inline-flex;
  flex: none;
  margin-top: 2px;
  color: var(--dsw-alias-state-warn-primary);
}

.cautionBody {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.warningList {
  padding-inline-start: 1.5em;
  list-style-type: decimal;
}

.cautionTitle {
  margin: 0;
  font-size: 13px;
  line-height: 20px;
  font-weight: 500;
}

.error {
  padding: 10px 12px;
  border-radius: var(--dsw-radius-md);
  background: color-mix(in srgb, var(--dsw-alias-state-error-primary) 10%, transparent);
}

.loading,
.progress {
  display: flex;
  align-items: center;
  justify-content: center;
}

.loading {
  min-height: 160px;
}

.progress {
  min-height: 32px;
}

@container (max-width: 480px) {
  .cardHeader {
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
  }

  .cardActions {
    flex-direction: column;
    align-items: stretch;
    width: 100%;
    margin-inline-start: 0;
  }

  .cardActions > button {
    width: 100%;
  }

  .actions {
    flex-direction: column;
    align-items: stretch;
  }

  .actions > button {
    width: 100%;
  }

  .linkRow {
    align-items: stretch;
    flex-direction: column;
    gap: 8px;
  }

  .linkPreview {
    flex: auto;
  }
}
"####;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_contract_is_embedded() {
        assert!(PAIRING_REQUESTS_CSS.contains(".request"));
        assert!(REMOTE_CONNECTION_SECTION_CSS.contains(".settings"));
        assert!(REMOTE_CONNECTION_SECTION_CSS.contains(".qr"));
    }
}
