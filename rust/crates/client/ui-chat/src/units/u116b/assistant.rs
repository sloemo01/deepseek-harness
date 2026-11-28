//! Compatibility exports for assistant Markdown row behavior owned by `u115a`.

pub use crate::units::u115a::assistant::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::assistant as canonical;
    use std::any::TypeId;

    #[test]
    fn compatibility_types_are_the_canonical_types() {
        assert_eq!(
            TypeId::of::<AssistantTurnProcessInput>(),
            TypeId::of::<canonical::AssistantTurnProcessInput>()
        );
        assert_eq!(
            TypeId::of::<AssistantMarkdownItem>(),
            TypeId::of::<canonical::AssistantMarkdownItem>()
        );
        assert_eq!(
            TypeId::of::<AssistantMarkdownFlags>(),
            TypeId::of::<canonical::AssistantMarkdownFlags>()
        );
        assert_eq!(
            TypeId::of::<FileTriggerTarget>(),
            TypeId::of::<canonical::FileTriggerTarget>()
        );
    }

    #[test]
    fn compatibility_media_resolution_is_the_canonical_behavior() {
        let base = "dsh-app://app/";
        let value = "/tmp/a%20b.png?x=1";
        assert_eq!(
            local_path_media_url(base, value),
            canonical::local_path_media_url(base, value)
        );
    }
}
