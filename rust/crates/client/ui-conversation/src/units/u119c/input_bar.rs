//! Native GPUI composer bar corresponding to `InputBar.tsx`.
//!
//! Decision logic is kept platform-neutral in [`derive_input_bar`] and the
//! intake/image-label helpers. The GPUI entity below owns only focusable text
//! presentation, pointer/keyboard gestures, slot invocation, localized copy,
//! and exact InputBar/ConversationRoot geometry.

use std::time::Duration;

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::{
    Animation, AnimationExt, AnyElement, Context, Div, EventEmitter, Focusable, Render,
    SharedString, Stateful, Subscription, Transformation, Window, div, prelude::*, px, radians,
    svg,
};
use dsh_ui_prelude::icons::icon_asset_path;
use dsh_ui_prelude::metrics::{composer as composer_metrics, radius};
use dsh_ui_prelude::{ActiveTheme, IconWeight, icon};

use super::super::u117a::input_machine::{
    CommandClaim, InputPhase, InputSubmitMode, SubmissionSource,
};
use super::super::u117a::l10n;
use super::layout::{ConversationPresentation, conversation_width_axis};

/// Composer bar presentation variant.
pub type InputBarVariant = ConversationPresentation;

/// Reactive facts projected by the owner. They intentionally mirror the
/// useInput/useSession/useProjection reads in `InputBar.tsx`; all branching is
/// pure and testable through [`derive_input_bar`].
#[derive(Clone, Debug, Default)]
pub struct InputBarFacts {
    pub live_input: bool,
    pub live_keyboard: bool,
    pub live_actions: bool,
    pub draft: String,
    pub draft_rev: u64,
    pub attachment_count: usize,
    pub queue_len: usize,
    pub phase: InputPhase,
    pub claim: Option<CommandClaim>,
    pub inert: bool,
    pub blocked: bool,
    pub removed: bool,
    pub running: bool,
    pub retryable_failure: bool,
    pub pending_human_input: bool,
    pub history_open: bool,
    pub submission_pending: bool,
    pub subagent: bool,
    pub continuable_subagent: bool,
    pub plan_active: bool,
    pub has_goal: bool,
    pub command_menu_open: bool,
    pub busy_enter: InputSubmitMode,
    pub workspace_trigger_available: bool,
    pub workspace_picker_open: bool,
    pub prompt_denied: bool,
    pub cancel_denied: bool,
    pub upload_denied: bool,
    pub uploads_pending: bool,
    pub notice: Option<(NoticeKind, SharedString, u64)>,
    pub toast: Option<(SharedString, u64)>,
    pub owner_placeholder: Option<SharedString>,
    pub session_present: bool,
    pub column_width: f32,
    pub user_width: Option<f32>,
    pub activity_expanded: bool,
    pub context_used_percent: Option<f32>,
}

/// Notice level of the input machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Error,
}

/// Pure branch result of `InputBar.tsx`.
#[derive(Clone, Debug, PartialEq)]
pub struct InputBarDecision {
    pub live: bool,
    pub empty: bool,
    pub disabled: bool,
    pub locked: bool,
    pub model_seat_locked: bool,
    pub machine_busy: bool,
    pub sending: bool,
    pub workspace_trigger: bool,
    pub editor_disabled: bool,
    pub editable: bool,
    pub steering_available: bool,
    pub can_steer_queue: bool,
    pub primary_stops: bool,
    pub primary_retries: bool,
    pub primary_disabled: bool,
    pub interruptible: bool,
    pub primary_submit_mode: InputSubmitMode,
    pub plain_message_draft: bool,
    pub primary_label_key: &'static str,
    pub show_primary: bool,
    pub can_accept_drop: bool,
}

impl Default for InputBarDecision {
    fn default() -> Self {
        derive_input_bar(&InputBarFacts::default())
    }
}

/// Submission-policy function from `input/submission-policy.ts`.
pub fn resolve_submit_mode(
    preferred: InputSubmitMode,
    running: bool,
    accelerated: bool,
    steering_available: bool,
) -> InputSubmitMode {
    if !running || !steering_available {
        return InputSubmitMode::Queue;
    }
    if !accelerated {
        return preferred;
    }
    match preferred {
        InputSubmitMode::Queue => InputSubmitMode::Steer,
        InputSubmitMode::Steer => InputSubmitMode::Queue,
    }
}

/// Derive every boolean branch and primary-button mode exactly as the TSX does.
pub fn derive_input_bar(facts: &InputBarFacts) -> InputBarDecision {
    let live = facts.live_input && facts.live_keyboard && facts.live_actions;
    let empty = facts.draft.trim().is_empty() && facts.attachment_count == 0;
    let disabled = facts.removed || facts.inert || !live || facts.blocked;
    let locked = disabled;
    let model_seat_locked = facts.removed || facts.inert || !live;
    let machine_busy = matches!(
        facts.phase,
        InputPhase::Adjudicating | InputPhase::Submitting | InputPhase::Sending
    );
    let sending = facts.phase == InputPhase::Sending;
    let workspace_trigger = facts.inert && !facts.removed && facts.workspace_trigger_available;
    let editor_disabled = facts.removed || (locked && !workspace_trigger);
    let editable = live && !locked && !machine_busy;
    let steering_available = !facts.subagent || facts.continuable_subagent;
    let can_steer_queue = !locked
        && !machine_busy
        && !facts.command_menu_open
        && empty
        && facts.running
        && steering_available
        && facts.queue_len > 0;
    let primary_stops = facts.running && !facts.subagent && !sending && (empty || facts.blocked);
    let primary_retries = !facts.running
        && !facts.subagent
        && empty
        && facts.retryable_failure
        && !facts.pending_human_input
        && facts.history_open
        && !facts.submission_pending
        && !disabled
        && facts.queue_len == 0
        && facts.phase == InputPhase::Plain;
    let primary_disabled = if primary_stops {
        facts.cancel_denied
    } else {
        (!primary_retries && empty) || disabled || machine_busy || facts.uploads_pending
    };
    let interruptible =
        facts.running && (facts.continuable_subagent || (sending && !facts.subagent));
    let primary_submit_mode =
        resolve_submit_mode(facts.busy_enter, facts.running, false, steering_available);
    let plain_message_draft =
        !empty && facts.phase == InputPhase::Plain && !facts.draft.trim_start().starts_with('/');
    let primary_label_key = if primary_stops {
        "input.stop"
    } else if sending {
        "input.sending"
    } else if primary_retries {
        "input.continue"
    } else if facts.running
        && steering_available
        && !disabled
        && !facts.uploads_pending
        && plain_message_draft
    {
        match primary_submit_mode {
            InputSubmitMode::Steer => "input.send.steer",
            InputSubmitMode::Queue => "input.send.queue",
        }
    } else {
        "input.send"
    };
    InputBarDecision {
        live,
        empty,
        disabled,
        locked,
        model_seat_locked,
        machine_busy,
        sending,
        workspace_trigger,
        editor_disabled,
        editable,
        steering_available,
        can_steer_queue,
        primary_stops,
        primary_retries,
        primary_disabled,
        interruptible,
        primary_submit_mode,
        plain_message_draft,
        primary_label_key,
        show_primary: !(if primary_stops {
            facts.cancel_denied
        } else {
            facts.prompt_denied
        }),
        can_accept_drop: !facts.upload_denied
            && (!facts.subagent || facts.continuable_subagent)
            && !locked
            && !machine_busy,
    }
}

/// Placeholder priority: owner value, unavailable, steer queue, plan, default.
pub fn input_placeholder(
    language: &str,
    facts: &InputBarFacts,
    decision: &InputBarDecision,
) -> String {
    if let Some(owner) = &facts.owner_placeholder {
        return owner.to_string();
    }
    let key = if decision.disabled {
        "placeholder.unavailable"
    } else if decision.can_steer_queue {
        "placeholder.steerQueue"
    } else if facts.plan_active {
        "placeholder.plan"
    } else {
        "placeholder.default"
    };
    l10n::t(language, key, &[])
}

/// Claim ghost hint: localized `hint.<command>` wins over the machine's own hint.
pub fn claim_hint(language: &str, facts: &InputBarFacts) -> Option<String> {
    let claim = facts.claim.as_ref()?;
    let Some(suffix) = facts.draft.strip_prefix(&claim.token) else {
        return None;
    };
    if !matches!(facts.phase, InputPhase::Claimed | InputPhase::Submitting) || suffix.trim() != "" {
        return None;
    }
    let raw = claim.hint.as_deref()?;
    let name = if claim.name == "goal" && facts.has_goal {
        "goal.active"
    } else {
        claim.name.as_str()
    };
    let key = format!("hint.{name}");
    let translated = l10n::t(language, &key, &[]);
    if translated == format!("conversation:{key}") {
        Some(raw.to_owned())
    } else {
        Some(translated)
    }
}

/// Host-advertised image limits used by intake pre-check and error copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageAttachmentLimits {
    pub media_types: &'static [&'static str],
    pub max_images_per_message: usize,
    pub max_image_bytes: u64,
    pub max_message_image_bytes: u64,
    pub max_image_dimension: u32,
}

/// File metadata available before native intake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntakeFile {
    pub media_type: String,
    pub bytes: u64,
    pub directory: bool,
}

pub fn is_image_media_type(value: &str) -> bool {
    matches!(
        value,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

/// `imageSizeText`: integral MiB has no decimal; fractional MiB keeps one.
pub fn image_size_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb.fract() == 0.0 {
        format!("{}MB", mb as u64)
    } else {
        format!("{mb:.1}MB")
    }
}

/// Refuse a would-be image-limit-breaking batch as a whole and return its copy key/args.
pub fn intake_rejection(
    language: &str,
    files: &[IntakeFile],
    existing_image_count: usize,
    existing_image_bytes: u64,
    continuable_child: bool,
    limits: Option<ImageAttachmentLimits>,
) -> Option<String> {
    if continuable_child
        && files
            .iter()
            .any(|file| file.directory || !is_image_media_type(&file.media_type))
    {
        return Some(l10n::t(language, "image.unsupportedType", &[]));
    }
    let limits = limits?;
    let images = files
        .iter()
        .filter(|file| limits.media_types.contains(&file.media_type.as_str()))
        .collect::<Vec<_>>();
    if existing_image_count + images.len() > limits.max_images_per_message {
        return Some(l10n::t(
            language,
            "image.tooMany",
            &[("count", &limits.max_images_per_message.to_string())],
        ));
    }
    if images
        .iter()
        .any(|file| file.bytes > limits.max_image_bytes)
    {
        return Some(l10n::t(
            language,
            "image.fileTooLarge",
            &[("size", &image_size_text(limits.max_image_bytes))],
        ));
    }
    let total = existing_image_bytes + images.iter().map(|file| file.bytes).sum::<u64>();
    if total > limits.max_message_image_bytes {
        return Some(l10n::t(
            language,
            "image.totalTooLarge",
            &[("size", &image_size_text(limits.max_message_image_bytes))],
        ));
    }
    None
}

/// Localized host attachment rejection copy (`attachmentErrorText`).
pub fn attachment_error_text(
    language: &str,
    reason: &str,
    limits: Option<ImageAttachmentLimits>,
) -> String {
    match reason {
        "MODEL_DOES_NOT_SUPPORT_IMAGES" => l10n::t(language, "image.modelUnsupported", &[]),
        "FILE_NOT_STAGED" => l10n::t(language, "file.notStaged", &[]),
        "IMAGE_TOO_MANY_PIXELS" => l10n::t(language, "image.tooManyPixels", &[]),
        "IMAGE_DIMENSION_TOO_LARGE" if limits.is_some() => l10n::t(
            language,
            "image.dimensionTooLarge",
            &[("size", &limits.unwrap().max_image_dimension.to_string())],
        ),
        "INVALID_IMAGE" | "IMAGE_TYPE_MISMATCH" => l10n::t(language, "image.unsupportedType", &[]),
        "TOO_MANY_IMAGES" if limits.is_some() => l10n::t(
            language,
            "image.tooMany",
            &[("count", &limits.unwrap().max_images_per_message.to_string())],
        ),
        "IMAGE_TOO_LARGE" if limits.is_some() => l10n::t(
            language,
            "image.fileTooLarge",
            &[("size", &image_size_text(limits.unwrap().max_image_bytes))],
        ),
        "IMAGES_TOO_LARGE" if limits.is_some() => l10n::t(
            language,
            "image.totalTooLarge",
            &[(
                "size",
                &image_size_text(limits.unwrap().max_message_image_bytes),
            )],
        ),
        _ => l10n::t(language, "image.sendFailed", &[("reason", reason)]),
    }
}

/// Slot positions declared by the composer contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputBarSlot {
    Overlay,
    Attachments,
    Permission,
    Plan,
    Left,
    Right,
    Model,
    Activity,
    Dock,
}

/// Renderer bridge supplied by the slot integration layer. It is called during
/// render with the slot and whether that seat is locked.
pub type InputBarSlotRenderer = Box<dyn Fn(InputBarSlot, bool) -> Option<AnyElement>>;

/// User-visible events emitted by the native composer.
#[derive(Clone, Debug, PartialEq)]
pub enum InputBarEvent {
    DraftChanged(String),
    Submit {
        draft: String,
        mode: InputSubmitMode,
        source: SubmissionSource,
    },
    Stop,
    RetryContinuation,
    ToggleCommandMenu,
    RequestWorkspace,
}

/// Complete construction/update inputs for the composer bar.
pub struct InputBarProps {
    pub facts: InputBarFacts,
    pub variant: InputBarVariant,
    pub language: SharedString,
    pub render_slot: Option<InputBarSlotRenderer>,
}

/// Native InputBar entity. The owner updates [`InputBarProps::facts`] and
/// consumes [`InputBarEvent`]; slot bodies remain host-provided native elements.
pub struct InputBar {
    props: InputBarProps,
    editor: EntityInput,
    subscription: Subscription,
    applied_draft_rev: u64,
}

type EntityInput = dsh_ui_prelude::gpui::Entity<ComposerInput>;

impl EventEmitter<InputBarEvent> for InputBar {}

impl InputBar {
    pub fn new(props: InputBarProps, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = props.language.to_string();
        let decision = derive_input_bar(&props.facts);
        let placeholder = input_placeholder(&language, &props.facts, &decision);
        let editor =
            cx.new(|cx| ComposerInput::new(Draft::new(&props.facts.draft), placeholder, cx));
        let subscription =
            cx.subscribe_in(&editor, window, |this, editor, event, _, cx| match event {
                ComposerInputEvent::DraftChanged => {
                    let text = editor.read(cx).draft().text().to_owned();
                    this.props.facts.draft = text.clone();
                    cx.emit(InputBarEvent::DraftChanged(text));
                }
                ComposerInputEvent::Submit { modified } => {
                    let decision = derive_input_bar(&this.props.facts);
                    if decision.primary_disabled || !decision.editable {
                        return;
                    }
                    let mode = resolve_submit_mode(
                        this.props.facts.busy_enter,
                        this.props.facts.running,
                        *modified,
                        decision.steering_available,
                    );
                    let draft = editor.read(cx).draft().text().to_owned();
                    cx.emit(InputBarEvent::Submit {
                        draft,
                        mode,
                        source: SubmissionSource::Enter,
                    });
                }
            });
        let applied_draft_rev = props.facts.draft_rev;
        Self {
            props,
            editor,
            subscription,
            applied_draft_rev,
        }
    }

    pub fn editor(&self) -> EntityInput {
        self.editor.clone()
    }

    /// Publish fresh owner facts. External draft revisions replace the native
    /// document without resetting undo history on every echo of the same text.
    pub fn update(&mut self, props: InputBarProps, cx: &mut Context<Self>) {
        let replace_draft = props.facts.draft_rev != self.applied_draft_rev
            && props.facts.draft != self.editor.read(cx).draft().text();
        let language = props.language.to_string();
        let decision = derive_input_bar(&props.facts);
        let placeholder = input_placeholder(&language, &props.facts, &decision);
        self.editor.update(cx, |editor, cx| {
            editor.set_placeholder(placeholder, cx);
            if replace_draft {
                editor.set_draft(Draft::new(&props.facts.draft), cx);
            }
        });
        self.applied_draft_rev = props.facts.draft_rev;
        self.props = props;
        cx.notify();
    }

    fn emit_primary(&mut self, cx: &mut Context<Self>) {
        let decision = derive_input_bar(&self.props.facts);
        if decision.primary_disabled {
            return;
        }
        if decision.primary_stops {
            cx.emit(InputBarEvent::Stop);
        } else if decision.primary_retries {
            cx.emit(InputBarEvent::RetryContinuation);
        } else {
            let draft = self.editor.read(cx).draft().text().to_owned();
            cx.emit(InputBarEvent::Submit {
                draft,
                mode: decision.primary_submit_mode,
                source: SubmissionSource::Click,
            });
        }
    }

    fn circular_button(
        id: &'static str,
        label: String,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = cx.theme().palette;
        div()
            .id(id)
            .flex()
            .flex_none()
            .w(px(composer_metrics::ROUND_BUTTON))
            .h(px(composer_metrics::ROUND_BUTTON))
            .items_center()
            .justify_center()
            .rounded(px(composer_metrics::ROUND_BUTTON / 2.0))
            .bg(if disabled {
                palette.alias_button_primary_dimmed
            } else {
                palette.alias_button_primary_fill
            })
            .text_color(palette.alias_label_on_color)
            .when(disabled, |button| button.opacity(0.55))
            .when(!disabled, |button| {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(palette.alias_button_primary_hover))
            })
            .child(div().hidden().child(label))
    }

    fn render_slot(&self, slot: InputBarSlot, locked: bool) -> Option<AnyElement> {
        self.props
            .render_slot
            .as_ref()
            .and_then(|render| render(slot, locked))
    }
}

impl Render for InputBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let facts = &self.props.facts;
        let decision = derive_input_bar(facts);
        let language = self.props.language.to_string();
        let palette = cx.theme().palette;
        let axis = conversation_width_axis(
            facts.column_width.max(1.0),
            facts.user_width,
            self.props.variant == ConversationPresentation::Embedded,
        );
        let hero = self.props.variant == ConversationPresentation::Hero;
        let placeholder = input_placeholder(&language, facts, &decision);
        let hint = claim_hint(&language, facts);
        let primary_label = l10n::t(&language, decision.primary_label_key, &[]);
        let stop_label = l10n::t(&language, "input.stop", &[]);
        let command_label = l10n::t(&language, "input.commands", &[]);

        let mut root = div()
            .flex()
            .flex_col()
            .w_full()
            .pb(px(if hero { 0.0 } else { 4.0 }))
            .px(px(axis.side_clearance))
            .text_size(px(14.0))
            .line_height(px(24.0))
            .text_color(palette.alias_label_primary);

        if let Some((kind, text, seq)) = &facts.notice
            && *kind == NoticeKind::Info
        {
            root = root.child(
                div()
                    .id(SharedString::from(format!("input-notice-{seq}")))
                    .mb(px(6.0))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(radius::MD))
                    .bg(palette.alias_bg_layer_2)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_label_secondary)
                    .child(text.clone()),
            );
        }

        if let Some((text, seq)) = &facts.toast {
            root = root.child(
                div()
                    .id(SharedString::from(format!("input-toast-{seq}")))
                    .mb(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(radius::MD))
                    .bg(palette.alias_state_error_secondary)
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(palette.alias_state_error_primary)
                    .child(icon("warning-outline").size(14.0))
                    .child(text.clone()),
            );
        }

        let overlay = self.render_slot(InputBarSlot::Overlay, decision.locked);
        let accessory: Option<AnyElement> = None;
        let attachments = self.render_slot(InputBarSlot::Attachments, decision.locked);

        let mut input_surface = div()
            .w_full()
            .min_h(px(if hero {
                composer_metrics::INPUT_MIN_HERO
            } else {
                composer_metrics::INPUT_MIN_DOCKED
            }))
            .pt(px(4.0))
            .pr(px(8.0))
            .pl(px(14.0));
        if decision.workspace_trigger {
            input_surface = input_surface
                .cursor_pointer()
                .child(placeholder)
                .text_color(palette.alias_label_tertiary);
        } else {
            input_surface = input_surface.child(
                div()
                    .id("composer-text-scroll")
                    .max_h(px(composer_metrics::TEXT_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .mr(px(composer_metrics::SCROLL_MARGIN_RIGHT))
                    .child(self.editor.clone()),
            );
        }
        if let Some(hint) = hint {
            input_surface =
                input_surface.child(div().text_color(palette.alias_label_tertiary).child(hint));
        }

        let mut card = div()
            .id("composer-card")
            .w_full()
            .max_w(px(axis.composer_card_max_width))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(composer_metrics::CARD_GAP))
            .pt(px(composer_metrics::CARD_PADDING_TOP))
            .rounded(px(composer_metrics::CARD_RADIUS))
            .border_1()
            .border_color(palette.alias_border_l2)
            .bg(palette.alias_bg_layer_1)
            .shadow(cx.theme().elevation_panel(palette.alias_border_l2))
            .when(decision.workspace_trigger, |card| card.cursor_pointer())
            .when(!decision.workspace_trigger, |card| {
                card.on_mouse_down(
                    dsh_ui_prelude::gpui::MouseButton::Left,
                    cx.listener(|this, _, window, _cx| {
                        if derive_input_bar(&this.props.facts).editable {
                            window.focus(&this.editor.read(_cx).focus_handle(_cx));
                        }
                    }),
                )
            })
            .when(decision.workspace_trigger, |card| {
                card.on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(InputBarEvent::RequestWorkspace);
                }))
            });
        if let Some(overlay) = overlay {
            card = card.child(div().absolute().inset_0().child(overlay));
        }
        if let Some(accessory) = accessory {
            card = card.child(accessory);
        }
        if let Some(attachments) = attachments {
            card = card.child(attachments);
        }
        card = card.child(input_surface);

        let permission = self.render_slot(InputBarSlot::Permission, decision.locked);
        let plan = self.render_slot(InputBarSlot::Plan, decision.locked);
        let left = self.render_slot(InputBarSlot::Left, decision.locked);
        let right = self.render_slot(InputBarSlot::Right, decision.locked);
        let model = self.render_slot(InputBarSlot::Model, decision.model_seat_locked);
        let activity = self.render_slot(InputBarSlot::Activity, decision.locked);

        let mut add = Self::circular_button("composer-add", command_label, decision.locked, cx)
            .child(icon("plus-outline").weight(IconWeight::Medium).size(14.0));
        if !decision.locked {
            add = add.on_click(cx.listener(|_, _, _, cx| {
                cx.emit(InputBarEvent::ToggleCommandMenu);
            }));
        }

        let mut tools = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(12.0))
            .child(add);
        if let Some(permission) = permission {
            tools = tools.child(permission);
        }
        if let Some(plan) = plan {
            tools = tools.child(plan);
        }
        if let Some(left) = left {
            tools = tools.child(left);
        }

        let mut trailing = div().flex().items_center().gap(px(8.0));
        if let Some(right) = right {
            trailing = trailing.child(right);
        }
        if let Some(model) = model {
            trailing = trailing.child(model);
        }
        if let Some(activity) = activity {
            trailing = trailing.child(activity);
        }

        if decision.interruptible && !facts.cancel_denied {
            let mut stop =
                Self::circular_button("composer-independent-stop", stop_label.clone(), false, cx)
                    .child(icon("stop-fill").size(14.0));
            stop = stop.on_click(cx.listener(|_, _, _, cx| cx.emit(InputBarEvent::Stop)));
            trailing = trailing.child(stop);
        }

        if decision.show_primary {
            let icon_element: AnyElement = if decision.primary_stops {
                icon("stop-fill").size(16.0).into_any_element()
            } else if decision.sending {
                svg()
                    .path(icon_asset_path("loading-outline", IconWeight::Regular))
                    .size(px(16.0))
                    .with_animation(
                        "composer-send-spin",
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |element, progress| {
                            element.with_transformation(Transformation::rotate(radians(
                                progress * std::f32::consts::TAU,
                            )))
                        },
                    )
                    .into_any_element()
            } else if decision.primary_retries {
                icon("triangle-right-fill").size(16.0).into_any_element()
            } else {
                icon("send-outline").size(16.0).into_any_element()
            };
            let mut primary = Self::circular_button(
                "composer-primary",
                primary_label,
                decision.primary_disabled,
                cx,
            )
            .child(icon_element);
            if !decision.primary_disabled {
                primary = primary.on_click(cx.listener(|this, _, _, cx| this.emit_primary(cx)));
            }
            trailing = trailing.child(primary);
        }

        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(px(composer_metrics::ROW_GAP))
                .pt(px(4.0))
                .px(px(8.0))
                .pb(px(8.0))
                .child(tools)
                .child(trailing),
        );
        root = root.child(card);

        let dock = if self.props.variant == ConversationPresentation::Docked {
            self.render_slot(InputBarSlot::Dock, decision.locked)
        } else {
            None
        };
        let mut dock_row = div()
            .w_full()
            .max_w(px(axis.content_width))
            .mx_auto()
            .pt(px(0.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .justify_end()
            .min_h(px(20.0));
        if let Some(dock) = dock {
            dock_row = dock_row.child(dock);
        }
        if let Some(percent) = facts.context_used_percent
            && !facts.activity_expanded
        {
            dock_row = dock_row.child(
                div()
                    .ml(px(8.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(palette.alias_label_tertiary)
                    .child(l10n::t(
                        &language,
                        "context.aria",
                        &[("percent", &format!("{percent:.0}%"))],
                    )),
            );
        }
        root.child(dock_row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> InputBarFacts {
        InputBarFacts {
            live_input: true,
            live_keyboard: true,
            live_actions: true,
            session_present: true,
            column_width: 1_000.0,
            ..InputBarFacts::default()
        }
    }

    #[test]
    fn derivation_matches_ts_primary_branches() {
        let mut f = facts();
        assert!(derive_input_bar(&f).primary_disabled);
        f.draft = "hello".into();
        let d = derive_input_bar(&f);
        assert!(!d.primary_disabled);
        assert_eq!(d.primary_label_key, "input.send");
        f.running = true;
        f.busy_enter = InputSubmitMode::Steer;
        let d = derive_input_bar(&f);
        assert_eq!(d.primary_label_key, "input.send.steer");
        assert_eq!(d.primary_submit_mode, InputSubmitMode::Steer);
    }

    #[test]
    fn steer_queue_hint_requires_empty_actionable_state() {
        let mut f = facts();
        f.running = true;
        f.queue_len = 2;
        assert!(derive_input_bar(&f).can_steer_queue);
        f.draft = "x".into();
        assert!(!derive_input_bar(&f).can_steer_queue);
    }

    #[test]
    fn submit_policy_complements_accelerated_busy_enter() {
        assert_eq!(
            resolve_submit_mode(InputSubmitMode::Queue, true, true, true),
            InputSubmitMode::Steer
        );
        assert_eq!(
            resolve_submit_mode(InputSubmitMode::Steer, true, false, true),
            InputSubmitMode::Steer
        );
        assert_eq!(
            resolve_submit_mode(InputSubmitMode::Steer, false, true, true),
            InputSubmitMode::Queue
        );
    }

    #[test]
    fn image_size_format_matches_ts() {
        assert_eq!(image_size_text(10 * 1024 * 1024), "10MB");
        assert_eq!(image_size_text(10 * 1024 * 1024 + 512 * 1024), "10.5MB");
    }

    #[test]
    fn intake_rejects_whole_limit_breaking_batch() {
        let limits = ImageAttachmentLimits {
            media_types: &["image/png"],
            max_images_per_message: 1,
            max_image_bytes: 100,
            max_message_image_bytes: 150,
            max_image_dimension: 8192,
        };
        let files = vec![IntakeFile {
            media_type: "image/png".into(),
            bytes: 20,
            directory: false,
        }];
        assert!(intake_rejection("en", &files, 1, 0, false, Some(limits)).is_some());
        assert!(intake_rejection("en", &files, 0, 140, false, Some(limits)).is_some());
    }
}
