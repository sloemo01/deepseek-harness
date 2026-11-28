//! Native render adapter for `ConversationRoot.module.css`.
//!
//! The component is deliberately thin: transcript/header/composer owners supply
//! native elements, while this frame owns the root axis, header box, width
//! handles, hero/docked/embedded placement, and settling visibility semantics.

use dsh_ui_prelude::gpui::{
    AnyElement, App, CursorStyle, IntoElement, RenderOnce, Window, div, prelude::*, px,
};
use dsh_ui_prelude::metrics::conversation as conversation_metrics;
use dsh_ui_prelude::{ActiveTheme, metrics::composer as composer_metrics};

use super::layout::{
    ConversationPresentation, ConversationSettling, composer_seat_geometry,
    conversation_width_axis, hero_composer_geometry, width_handle_geometry,
};

/// One frame of the conversation skeleton. Elements are supplied by their
/// owners; this adapter owns only geometry and visual ordering.
pub struct ConversationRootFrame {
    pub presentation: ConversationPresentation,
    pub settling: ConversationSettling,
    pub column_width: f32,
    pub user_width: Option<f32>,
    pub width_handles: bool,
    pub header: Option<AnyElement>,
    pub transcript: Option<AnyElement>,
    pub composer: Option<AnyElement>,
}

impl ConversationRootFrame {
    pub fn docked(column_width: f32) -> Self {
        Self {
            presentation: ConversationPresentation::Docked,
            settling: ConversationSettling::Stable,
            column_width,
            user_width: None,
            width_handles: true,
            header: None,
            transcript: None,
            composer: None,
        }
    }

    pub fn hero(column_width: f32) -> Self {
        Self {
            presentation: ConversationPresentation::Hero,
            ..Self::docked(column_width)
        }
    }

    pub fn presentation(mut self, presentation: ConversationPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    pub fn settling(mut self, settling: ConversationSettling) -> Self {
        self.settling = settling;
        self
    }

    pub fn user_width(mut self, width: Option<f32>) -> Self {
        self.user_width = width;
        self
    }

    pub fn header(mut self, header: AnyElement) -> Self {
        self.header = Some(header);
        self
    }

    pub fn transcript(mut self, transcript: AnyElement) -> Self {
        self.transcript = Some(transcript);
        self
    }

    pub fn composer(mut self, composer: AnyElement) -> Self {
        self.composer = Some(composer);
        self
    }
}

impl RenderOnce for ConversationRootFrame {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = cx.theme().palette;
        let embedded = self.presentation == ConversationPresentation::Embedded;
        let hero = self.presentation == ConversationPresentation::Hero;
        let axis = conversation_width_axis(self.column_width.max(1.0), self.user_width, embedded);
        let seat = composer_seat_geometry(self.settling);
        let handle = width_handle_geometry(self.column_width.max(1.0), axis.content_width, 0.0);

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .min_h_0()
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary);

        if let Some(header) = self.header {
            root = root.child(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .w_full()
                    .min_h(px(conversation_metrics::HEADER_MIN_HEIGHT))
                    .pt(px(conversation_metrics::HEADER_PADDING_TOP))
                    .pr(px(conversation_metrics::HEADER_PADDING_RIGHT))
                    .pl(px(conversation_metrics::HEADER_PADDING_LEFT))
                    .border_b(px(0.5))
                    .border_color(palette.alias_border_l2)
                    .child(header),
            );
        }

        let mut body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden();
        if let Some(transcript) = self.transcript {
            body = body.child(
                div()
                    .w_full()
                    .max_w(px(axis.content_width))
                    .mx_auto()
                    .h_full()
                    .child(transcript),
            );
        }

        if self.width_handles {
            for right in [false, true] {
                let mut strip = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(if right {
                        handle.right_width
                    } else {
                        handle.left_width
                    }))
                    .cursor(CursorStyle::ResizeLeftRight);
                let center = self.column_width.max(1.0) / 2.0;
                let strip_width = if right {
                    handle.right_width
                } else {
                    handle.left_width
                };
                let x = if right {
                    center + handle.right_center_offset
                } else {
                    (center - handle.left_center_offset - strip_width).max(0.0)
                };
                body = body.child(strip.left(px(x)));
            }
        }

        if let Some(composer) = self.composer {
            if hero {
                let hero_geometry = hero_composer_geometry(axis);
                body = body.child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(hero_geometry.width))
                                .pb(px(hero_geometry.bottom_foot))
                                .px(px(conversation_metrics::HERO_PADDING_X))
                                .child(composer),
                        ),
                );
            } else if !seat.hidden {
                body = body.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(seat.sticky_bottom))
                        .pt(px(seat.fade_height))
                        .child(composer),
                );
            }
        }
        root.child(body)
    }
}

/// Exact width constants exposed for host code that cannot use the frame.
pub fn composer_card_max_width(column_width: f32, user_width: Option<f32>, embedded: bool) -> f32 {
    conversation_width_axis(column_width, user_width, embedded).composer_card_max_width
}

/// Re-export the shared text input minimum for adapters that render outside
/// `InputBar` (hero uses 52px, docked uses 36px).
pub fn composer_input_min_height(hero: bool) -> f32 {
    if hero {
        composer_metrics::INPUT_MIN_HERO
    } else {
        composer_metrics::INPUT_MIN_DOCKED
    }
}
