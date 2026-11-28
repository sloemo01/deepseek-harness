//! Stable embedded asset identities shared by asset-producing and consuming adapters.

pub const BRAND_FONT_MONTSERRAT_LIGHT: &str = "fonts/montserrat-light.woff2";
pub const BRAND_FONT_MONTSERRAT_REGULAR: &str = "fonts/montserrat-regular.woff2";
pub const BRAND_FONT_MONTSERRAT_MEDIUM: &str = "fonts/montserrat-medium.woff2";
pub const STATIC_ASSET_BREACH_ATLAS: &str = "assets/ui-brand-official/breach-atlas.webp";
pub const STATIC_ASSET_RUNNING_WHALE_2X: &str = "assets/ui-chat/running-whale@2x.png";
pub const STATIC_ASSET_ONBOARDING_BACK: &str = "assets/ui-settings-account/onboarding-back.svg";
pub const STATIC_ASSET_ONBOARDING_CODE: &str = "assets/ui-settings-account/onboarding-code.svg";
pub const STATIC_ASSET_ONBOARDING_COMPACT: &str =
    "assets/ui-settings-account/onboarding-compact.svg";
pub const STATIC_ASSET_ONBOARDING_DETAILED: &str =
    "assets/ui-settings-account/onboarding-detailed.svg";
pub const STATIC_ASSET_ONBOARDING_OFFICE: &str = "assets/ui-settings-account/onboarding-office.svg";
pub const STATIC_ASSET_ONBOARDING_RECHARGE: &str =
    "assets/ui-settings-account/onboarding-recharge.webp";
pub const STATIC_ASSET_ONBOARDING_RECHARGE_DARK: &str =
    "assets/ui-settings-account/onboarding-recharge-dark.webp";
pub const STATIC_ASSET_ONBOARDING_RECHARGE_ZH: &str =
    "assets/ui-settings-account/onboarding-recharge-zh.webp";
pub const STATIC_ASSET_ONBOARDING_RECHARGE_ZH_DARK: &str =
    "assets/ui-settings-account/onboarding-recharge-zh-dark.webp";
pub const STATIC_ASSET_ONBOARDING_STANDARD: &str =
    "assets/ui-settings-account/onboarding-standard.svg";
pub const STATIC_ASSET_ONBOARDING_WELCOME: &str =
    "assets/ui-settings-account/onboarding-welcome.webp";
pub const STATIC_ASSET_ONBOARDING_WELCOME_DARK: &str =
    "assets/ui-settings-account/onboarding-welcome-dark.webp";
pub const STATIC_ASSET_ONBOARDING_WELCOME_ZH: &str =
    "assets/ui-settings-account/onboarding-welcome-zh.webp";
pub const STATIC_ASSET_ONBOARDING_WELCOME_ZH_DARK: &str =
    "assets/ui-settings-account/onboarding-welcome-zh-dark.webp";

/// Brand font asset keys in canonical order.
pub const BRAND_FONT_PATHS: &[&str] = &[
    BRAND_FONT_MONTSERRAT_LIGHT,
    BRAND_FONT_MONTSERRAT_REGULAR,
    BRAND_FONT_MONTSERRAT_MEDIUM,
];

/// Static product artwork keys in canonical order.
pub const STATIC_ASSET_PATHS: &[&str] = &[
    STATIC_ASSET_BREACH_ATLAS,
    STATIC_ASSET_RUNNING_WHALE_2X,
    STATIC_ASSET_ONBOARDING_BACK,
    STATIC_ASSET_ONBOARDING_CODE,
    STATIC_ASSET_ONBOARDING_COMPACT,
    STATIC_ASSET_ONBOARDING_DETAILED,
    STATIC_ASSET_ONBOARDING_OFFICE,
    STATIC_ASSET_ONBOARDING_RECHARGE,
    STATIC_ASSET_ONBOARDING_RECHARGE_DARK,
    STATIC_ASSET_ONBOARDING_RECHARGE_ZH,
    STATIC_ASSET_ONBOARDING_RECHARGE_ZH_DARK,
    STATIC_ASSET_ONBOARDING_STANDARD,
    STATIC_ASSET_ONBOARDING_WELCOME,
    STATIC_ASSET_ONBOARDING_WELCOME_DARK,
    STATIC_ASSET_ONBOARDING_WELCOME_ZH,
    STATIC_ASSET_ONBOARDING_WELCOME_ZH_DARK,
];
