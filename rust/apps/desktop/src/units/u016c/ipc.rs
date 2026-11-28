//! IPC sender authentication and small payload state machines owned by `main.ts`.

use url::Url;

use super::windowing::{APPLICATION_URL, SCHEME};

/// Identity facts Electron exposes for an IPC sender. Ids are opaque integers
/// in the native adapter; equality, not their value, is meaningful here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameIdentity {
    pub window_id: u64,
    pub contents_id: u64,
    pub main_frame: bool,
    pub frame_url: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnedWindowIdentity {
    pub window_id: u64,
    pub contents_id: u64,
    pub destroyed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SenderRejection {
    UnownedRenderer,
    NonPrimaryFrame,
    UnownedFrame,
}

impl std::fmt::Display for SenderRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnownedRenderer => {
                f.write_str("dsh desktop: rejected IPC from an unowned renderer")
            }
            Self::NonPrimaryFrame => {
                f.write_str("dsh desktop: rejected startup failure from a non-primary frame")
            }
            Self::UnownedFrame => {
                f.write_str("desktop welcome: rejected locale request from an unowned frame")
            }
        }
    }
}

impl std::error::Error for SenderRejection {}

fn app_document_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| url.scheme() == SCHEME && matches!(url.host_str(), Some("app")))
}

/// Main-owned product IPC accepts only the current primary window's main frame.
pub fn assert_product_sender(
    frame: &FrameIdentity,
    main_window: Option<OwnedWindowIdentity>,
) -> Result<(), SenderRejection> {
    let Some(owner) = main_window else {
        return Err(SenderRejection::UnownedRenderer);
    };
    if owner.destroyed
        || frame.window_id != owner.window_id
        || frame.contents_id != owner.contents_id
        || !frame.main_frame
        || !app_document_url(&frame.frame_url)
    {
        return Err(SenderRejection::UnownedRenderer);
    }
    Ok(())
}

/// Boot-failure reports use the same owner check but carry a distinct error in
/// the oracle. They do not require the frame URL because the failing document
/// can still be the primary application frame before navigation settles.
pub fn assert_boot_failure_sender(
    frame: &FrameIdentity,
    main_window: Option<OwnedWindowIdentity>,
) -> Result<(), SenderRejection> {
    let Some(owner) = main_window else {
        return Err(SenderRejection::NonPrimaryFrame);
    };
    if frame.window_id != owner.window_id
        || frame.contents_id != owner.contents_id
        || !frame.main_frame
    {
        return Err(SenderRejection::NonPrimaryFrame);
    }
    Ok(())
}

/// Rust's `&str` already proves the oracle's `typeof message === 'string'`
/// payload validation; empty startup failures remain valid.
pub fn validate_boot_failure_message(_message: &str) -> bool {
    true
}

/// Locale bootstrap additionally pins the frame origin to `dsh-app://app`.
pub fn assert_locale_bootstrap_sender(
    frame: &FrameIdentity,
    main_window: Option<OwnedWindowIdentity>,
) -> Result<(), SenderRejection> {
    let Some(owner) = main_window else {
        return Err(SenderRejection::UnownedFrame);
    };
    let application_origin = Url::parse(APPLICATION_URL)
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|_| format!("{SCHEME}://app"));
    let frame_origin = Url::parse(&frame.frame_url)
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default();
    if frame.window_id != owner.window_id
        || frame.contents_id != owner.contents_id
        || !frame.main_frame
        || frame_origin != application_origin
    {
        return Err(SenderRejection::UnownedFrame);
    }
    Ok(())
}

/// Events which the oracle silently ignores rather than rejecting. They still
/// require the owned main frame and the application document URL.
pub fn accepts_owned_application_event(
    frame: &FrameIdentity,
    main_window: Option<OwnedWindowIdentity>,
) -> bool {
    main_window.is_some_and(|owner| {
        !owner.destroyed
            && frame.window_id == owner.window_id
            && frame.contents_id == owner.contents_id
            && frame.main_frame
            && frame.frame_url.starts_with(APPLICATION_URL)
    })
}

/// `localeChanged` in the oracle validates the sender frame and payload type,
/// but does not inspect the frame URL. Preserve that exact trust boundary.
pub fn accepts_locale_changed(
    frame: &FrameIdentity,
    main_window: Option<OwnedWindowIdentity>,
    payload_is_string: bool,
) -> bool {
    payload_is_string
        && main_window.is_some_and(|owner| {
            !owner.destroyed
                && frame.window_id == owner.window_id
                && frame.contents_id == owner.contents_id
                && frame.main_frame
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

impl DesktopUpdateChannel {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "nightly" => Some(Self::Nightly),
            "stable" => Some(Self::Stable),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

/// Overlapping channel changes share one mutable `changing` flag: it clears
/// only when the last request settles, including failures.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ChannelRequestCounter {
    active: u32,
}

impl ChannelRequestCounter {
    pub fn begin(&mut self) -> bool {
        self.active = self
            .active
            .checked_add(1)
            .expect("channel request counter exhausted");
        true
    }

    /// Returns the published `changing` value after one request settles.
    pub fn finish(&mut self) -> bool {
        self.active = self.active.saturating_sub(1);
        self.active > 0
    }

    pub fn active(&self) -> u32 {
        self.active
    }
}

/// Locale bootstrap payload returned to the owned renderer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocaleBootstrap {
    pub languages: Vec<String>,
    pub preference: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> FrameIdentity {
        FrameIdentity {
            window_id: 7,
            contents_id: 42,
            main_frame: true,
            frame_url: APPLICATION_URL.into(),
        }
    }

    fn owner() -> OwnedWindowIdentity {
        OwnedWindowIdentity {
            window_id: 7,
            contents_id: 42,
            destroyed: false,
        }
    }

    #[test]
    fn product_ipc_requires_current_window_main_app_frame() {
        assert_eq!(assert_product_sender(&frame(), Some(owner())), Ok(()));
        for modified in [
            FrameIdentity {
                window_id: 8,
                ..frame()
            },
            FrameIdentity {
                contents_id: 43,
                ..frame()
            },
            FrameIdentity {
                main_frame: false,
                ..frame()
            },
            FrameIdentity {
                frame_url: "dsh-app://shell/".into(),
                ..frame()
            },
        ] {
            assert_eq!(
                assert_product_sender(&modified, Some(owner())),
                Err(SenderRejection::UnownedRenderer)
            );
        }
        assert_eq!(
            assert_product_sender(&frame(), None),
            Err(SenderRejection::UnownedRenderer)
        );
    }

    #[test]
    fn specialized_sender_checks_preserve_distinct_trust_boundaries() {
        assert_eq!(assert_boot_failure_sender(&frame(), Some(owner())), Ok(()));
        let subframe = FrameIdentity {
            main_frame: false,
            ..frame()
        };
        assert_eq!(
            assert_boot_failure_sender(&subframe, Some(owner())),
            Err(SenderRejection::NonPrimaryFrame)
        );
        assert_eq!(
            assert_locale_bootstrap_sender(&frame(), Some(owner())),
            Ok(())
        );
        let shell = FrameIdentity {
            frame_url: "dsh-app://shell/".into(),
            ..frame()
        };
        assert_eq!(
            assert_locale_bootstrap_sender(&shell, Some(owner())),
            Err(SenderRejection::UnownedFrame)
        );
        assert!(accepts_locale_changed(&shell, Some(owner()), true));
        assert!(!accepts_locale_changed(&shell, Some(owner()), false));
        assert!(!accepts_owned_application_event(&shell, Some(owner())));
    }

    #[test]
    fn update_channels_and_overlapping_request_counter_match_public_state() {
        assert_eq!(
            DesktopUpdateChannel::parse("nightly"),
            Some(DesktopUpdateChannel::Nightly)
        );
        assert_eq!(
            DesktopUpdateChannel::parse("stable"),
            Some(DesktopUpdateChannel::Stable)
        );
        assert_eq!(DesktopUpdateChannel::parse("beta"), None);
        let mut counter = ChannelRequestCounter::default();
        counter.begin();
        counter.begin();
        assert!(counter.finish());
        assert_eq!(counter.active(), 1);
        assert!(!counter.finish());
        assert_eq!(counter.active(), 0);
    }
}
