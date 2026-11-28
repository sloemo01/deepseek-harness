//! Same-origin owner endpoints the share sign-in calls, without leading slashes.
pub const OWNER_LOGIN_CANCEL_ROUTE: &str = "api/liveshare.ownerLoginCancel";
pub const OWNER_LOGIN_REDEEM_ROUTE: &str = "api/liveshare.ownerLoginRedeem";
pub const OWNER_LOGIN_START_ROUTE: &str = "api/liveshare.ownerLoginStart";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerRoutes {
    pub owner_login_cancel: &'static str,
    pub owner_login_redeem: &'static str,
    pub owner_login_start: &'static str,
}
pub const OWNER_ROUTES: OwnerRoutes = OwnerRoutes {
    owner_login_cancel: OWNER_LOGIN_CANCEL_ROUTE,
    owner_login_redeem: OWNER_LOGIN_REDEEM_ROUTE,
    owner_login_start: OWNER_LOGIN_START_ROUTE,
};
