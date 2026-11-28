use dsh_browser_use_browser_use::units::u108a::provider::{Capability, ProviderName, Registry};
pub use dsh_browser_use_browser_use::units::u108a::provider::{Driver, DriverTool, Registration};

pub enum ComputerUse {}

impl Capability for ComputerUse {
    const NAME: &'static str = "computer use";
}

pub type ComputerUseRegistry = Registry<ComputerUse>;
pub type ComputerUseProviderName = ProviderName<ComputerUse>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_occupied_computer_slot_until_release() {
        let registry = ComputerUseRegistry::default();
        assert!(registry.provider_name().is_none());
        let active = registry
            .register(ComputerUseProviderName::new("cua-driver-mcp"))
            .unwrap();
        let error = registry
            .register(ComputerUseProviderName::new("cua-driver-native"))
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "computer use provider \"cua-driver-mcp\" is already registered"
        );
        drop(active);
        let _replacement = registry
            .register(ComputerUseProviderName::new("cua-driver-native"))
            .unwrap();
        assert_eq!(
            registry.provider_name().unwrap().as_str(),
            "cua-driver-native"
        );
    }
}
