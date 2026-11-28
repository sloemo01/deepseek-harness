//! Owner identity constants shared by the owner host and its browser face.

/// Error code answered when a creation request arrives without a verified identity.
pub const OWNER_LOGIN_REQUIRED: &str = "owner-login-required";

/// Error code answered when the Relay at the effective address does not bind owner identity.
pub const RELAY_UPGRADE_REQUIRED: &str = "relay-upgrade-required";

/// Label a verified subject that carries no display name.
///
/// The label comes from the identity itself, so no surface borrows the signed-in viewer's name
/// and none invents one from an unverified display name.
pub fn identity_subject_label(subject_id: &str) -> String {
    let trimmed = subject_id.trim();
    let tail = trimmed
        .rsplit_once(':')
        .map(|(_, tail)| tail)
        .unwrap_or(trimmed);
    if tail.is_empty() { trimmed } else { tail }.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_the_subject_tail_without_inventing_identity() {
        assert_eq!(identity_subject_label("feishu:tenant:ou_123"), "ou_123");
        assert_eq!(identity_subject_label("plain"), "plain");
        assert_eq!(identity_subject_label("provider:"), "provider:");
        assert_eq!(identity_subject_label("  a:b  "), "b");
    }
}
