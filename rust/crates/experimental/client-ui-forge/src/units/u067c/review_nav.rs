//! Review-page navigation count presentation.

/// Largest count the row spells out; larger counts show as this number followed by `+`.
pub const MAX_SHOWN: u64 = 99;

pub fn review_nav_count_text(count: u64) -> Option<String> {
    if count == 0 {
        None
    } else if count > MAX_SHOWN {
        Some(format!("{MAX_SHOWN}+"))
    } else {
        Some(count.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_is_hidden_at_zero_and_capped() {
        assert_eq!(review_nav_count_text(0), None);
        assert_eq!(review_nav_count_text(3).as_deref(), Some("3"));
        assert_eq!(review_nav_count_text(100).as_deref(), Some("99+"));
    }
}
