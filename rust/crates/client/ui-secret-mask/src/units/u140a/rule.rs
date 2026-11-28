//! The `secret` UserText rule. A value is recognized by its published format
//! alone: provider key and token prefixes, JSON Web Tokens, private key
//! blocks, and the password of an address that carries credentials. Free-form
//! passwords and `name=value` assignments have no such format and stay plain.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/secret-rule.ts`.
//!
//! The TypeScript rule is registered into the `UserTextRegistry` owned by
//! `@deepseek-ai/dsh-client-ui-conversation`; that registry does not exist in
//! the Rust tree yet, so the port defines the narrow rule surface here. The
//! shape mirrors the source contract: an id, a same-start tie-break order, and
//! a forward `match` query. Integration with the conversation user-text
//! pipeline is a documented hook outside this unit's ownership.

use super::scanner::{CredentialScanner, SecretNode};

/// Node id contributed by this rule.
pub const RULE_ID: &str = "secret";

/// One user-text rule, mirroring `UserTextRule<'secret'>`: the evaluator asks
/// for the nearest node at or after a byte offset.
pub trait UserTextRule {
    fn id(&self) -> &'static str;
    /// Same-start ties with other rules resolve by ascending order; the
    /// credential rule orders at 0 so a tie draws the credential masked.
    fn order(&self) -> i32;
    /// The nearest node at or after `from`, or none. Reads no Facts, so Facts
    /// changes never invalidate its queries.
    fn match_at(&self, text: &str, from: usize) -> Option<SecretNode>;
}

/// The credential matcher produced by [`create_secret_rule`]. Each instance
/// owns a scanner.
pub struct SecretRule {
    scanner: CredentialScanner,
}

impl UserTextRule for SecretRule {
    fn id(&self) -> &'static str {
        RULE_ID
    }

    fn order(&self) -> i32 {
        0
    }

    fn match_at(&self, text: &str, from: usize) -> Option<SecretNode> {
        self.scanner.match_at(text, from)
    }
}

/// Create the credential matcher.
pub fn create_secret_rule() -> SecretRule {
    SecretRule {
        scanner: CredentialScanner::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_identity_matches_the_source_contract() {
        let rule = create_secret_rule();
        assert_eq!(rule.id(), "secret");
        assert_eq!(rule.order(), 0);
    }

    #[test]
    fn forward_queries_page_through_the_text() {
        let first = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0".repeat(8)[..36].to_string());
        let second = format!("sk-{}", "0123456789abcdef".repeat(2));
        let text = format!("{} 和 {}", first, second);
        let rule = create_secret_rule();
        let one = rule.match_at(&text, 0).expect("first node");
        assert_eq!(text[one.start..one.end], first);
        let gap = rule.match_at(&text, one.end).expect("second node");
        assert_eq!(text[gap.start..gap.end], second);
        assert!(rule.match_at(&text, gap.end).is_none());
    }
}
