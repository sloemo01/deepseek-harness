//! Frame-wide quota notice state and native Toast presentation.

use std::rc::Rc;

use crate::units::u115a::locale::t;
use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaNoticeCode {
    Quota,
    AccountQuota,
}

impl QuotaNoticeCode {
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "QUOTA" => Some(Self::Quota),
            "ACCOUNT_QUOTA" => Some(Self::AccountQuota),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quota => "QUOTA",
            Self::AccountQuota => "ACCOUNT_QUOTA",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaNoticeState {
    pub code: QuotaNoticeCode,
    pub seq: u64,
}

/// Frame-wide notice owner. A live append may replace the latest notice unless
/// a shown specialized surface holds it open; dismissal clears all holds.
#[derive(Clone, Debug, Default)]
pub struct QuotaNoticeCenter {
    current: Option<QuotaNoticeState>,
    next_seq: u64,
    holds: u64,
}

impl QuotaNoticeCenter {
    pub fn current(&self) -> Option<&QuotaNoticeState> {
        self.current.as_ref()
    }

    /// Publish a stable quota failure code. Other failures are ignored.
    pub fn publish(&mut self, code: &str) -> bool {
        let Some(code) = QuotaNoticeCode::parse(code) else {
            return false;
        };
        if self.holds > 0 && self.current.is_some() {
            return false;
        }
        self.next_seq += 1;
        self.current = Some(QuotaNoticeState {
            code,
            seq: self.next_seq,
        });
        true
    }

    pub fn dismiss(&mut self) {
        self.current = None;
        self.holds = 0;
    }

    /// Acquire a hold. The returned guard is represented by this center's
    /// `release_hold`; specialized UI owners tie that call to their lifetimes.
    pub fn keep_open(&mut self) -> bool {
        if self.current.is_none() {
            return false;
        }
        self.holds += 1;
        true
    }

    pub fn release_hold(&mut self) {
        self.holds = self.holds.saturating_sub(1);
    }
}

pub type QuotaAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// Render the generic Toast fallback for the live notice. Slot-chain occupants
/// can replace this surface using the same owner data; the host never renders
/// anything while no notice is live.
pub fn render_quota_notice_host(
    notice: Option<&QuotaNoticeState>,
    dismiss: QuotaAction,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let Some(notice) = notice else {
        return div().into_any_element();
    };
    let p = cx.theme().palette;
    let key = notice.seq;
    let _surface_key = format!("quota-notice-{key}");
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(10.0))
        .bg(p.alias_bg_layer_1)
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary)
        .child(
            icon("warning-outline")
                .size(18.0)
                .color(p.alias_state_warn_primary),
        )
        .child(t(locale, "message.failure.quota"))
        .child(
            div()
                .id("quota-notice-dismiss")
                .ml(px(6.0))
                .cursor_pointer()
                .text_color(p.alias_label_tertiary)
                .on_click(move |_, window, cx| dismiss(window, cx))
                .child("×"),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_quota_rekeys_unheld_notice_and_holds_block_replacement() {
        let mut center = QuotaNoticeCenter::default();
        assert!(center.publish("QUOTA"));
        let first = center.current().unwrap().seq;
        assert!(center.publish("ACCOUNT_QUOTA"));
        assert_ne!(center.current().unwrap().seq, first);
        assert!(center.keep_open());
        let held = center.current().unwrap().seq;
        assert!(!center.publish("QUOTA"));
        assert_eq!(center.current().unwrap().seq, held);
        center.dismiss();
        assert!(center.current().is_none());
        assert!(!center.publish("AUTH"));
    }
}
