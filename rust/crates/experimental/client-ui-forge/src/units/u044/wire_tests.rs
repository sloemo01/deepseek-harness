//! Golden wire-shape checks for the TypeScript-compatible serde vocabulary.

#[cfg(test)]
mod tests {
    use crate::units::u044::types::*;
    use serde_json::json;

    #[test]
    fn tagged_local_scope_uses_kebab_case_kind() {
        let scope = ForgeLocalScope::Branch {
            base: Some("main".into()),
            commits: None,
        };
        assert_eq!(
            serde_json::to_value(&scope).unwrap(),
            json!({"kind":"branch","base":"main"})
        );
        assert_eq!(
            serde_json::to_value(&ForgeLocalScope::Unstaged).unwrap(),
            json!({"kind":"unstaged"})
        );
    }

    #[test]
    fn change_request_ref_uses_camel_case_fields() {
        let r = ChangeRequestRef {
            repository: ForgeRepository {
                forge: "github".into(),
                host: "github.com".into(),
                owner: "o".into(),
                name: "r".into(),
            },
            number: 42,
        };
        let value = serde_json::to_value(&r).unwrap();
        assert_eq!(
            value,
            json!({"repository":{"forge":"github","host":"github.com","owner":"o","name":"r"},"number":42})
        );
    }

    #[test]
    fn review_write_result_boolean_envelope_round_trips() {
        assert_eq!(
            serde_json::to_value(&ForgeReviewWriteResult::Ok).unwrap(),
            json!({"ok":true})
        );
        let failure = ForgeReviewWriteResult::Failure {
            code: ReviewWriteFailureCode::Stale,
            message: "moved".into(),
        };
        assert_eq!(
            serde_json::to_value(&failure).unwrap(),
            json!({"ok":false,"code":"stale","message":"moved"})
        );
        assert_eq!(
            serde_json::from_value::<ForgeReviewWriteResult>(json!({"ok":true})).unwrap(),
            ForgeReviewWriteResult::Ok
        );
    }

    #[test]
    fn frames_use_type_discriminator() {
        let frame = ForgeChangeRequestStatesFrame::Baseline { states: vec![] };
        assert_eq!(
            serde_json::to_value(&frame).unwrap(),
            json!({"type":"baseline","states":[]})
        );
    }
}
