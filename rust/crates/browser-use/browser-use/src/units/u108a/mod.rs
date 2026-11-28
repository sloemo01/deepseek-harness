pub mod provider;
use provider::{Capability, Registry};
pub use provider::{Driver, DriverTool, ProviderName, Registration};

pub enum BrowserUse {}

impl Capability for BrowserUse {
    const NAME: &'static str = "browser use";
}

pub type BrowserUseRegistry = Registry<BrowserUse>;
pub type BrowserUseProviderName = ProviderName<BrowserUse>;
