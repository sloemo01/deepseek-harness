//! Product boot validation for trusted browser-shell injection tables.

use crate::units::u143c::IndexInjection;

use super::styling::{InlineStyleViolation, validate_no_inline_styles};

/// Validate security-sensitive rows before a product adapter applies them.
///
/// The wire interpreter continues to understand legacy/static-worker `style`
/// rows, but the product shell must never execute them: styles are compiled
/// into the external asset declared by the shell entry.
pub fn validate_product_injections(rows: &[IndexInjection]) -> Result<(), InlineStyleViolation> {
    validate_no_inline_styles(rows)
}
