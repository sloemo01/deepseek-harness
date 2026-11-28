use std::fmt;

/// Renderer assembly failures that must escape component error containment.
///
/// This is the exact counterpart of the browser package's `SlotAssemblyError`:
/// registrant crashes are containable, while a missing scope provider, strict
/// hook source, locale face, or renderer tree is a boot/composition defect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SlotAssemblyError(pub String);

impl SlotAssemblyError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for SlotAssemblyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SlotAssemblyError {}
