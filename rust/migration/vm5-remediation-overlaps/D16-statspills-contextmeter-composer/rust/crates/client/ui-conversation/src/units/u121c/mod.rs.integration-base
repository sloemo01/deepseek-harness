//! Conversation contract, registry, input-policy, and stop-sequence port.
//!
//! Cross-lane service seams are narrow traits documented in the modules;
//! GPUI rendering lives in `u125a`.

pub mod contracts;
pub mod decorations;
pub mod image_labels;
pub mod input;
pub mod prompt;
pub mod registries;
pub mod shortcut;
pub mod stop;

pub use contracts::{
    ComposerBlock, ContextOccupancy, ContextPressureProjection, ContextProducerView, ContextRole,
    ConversationPhase, ConversationStoreState, ConversationViewRequest, KnownContextForm,
    PositionedSystem, SessionEvent, SessionLifecycleSnapshot, SurfaceOp, SystemPromptState,
    TextInteractionTrigger, ViewTab, context_occupancy, conversation_phase, inspect_system_prompt,
    replacement_event, system_message_event,
};
pub use decorations::{TextRefRange, scan_text_refs};
pub use image_labels::{
    attachment_error_text, attachment_error_text_for_language, image_size_text,
};
pub use input::{
    BUSY_ENTER_BEHAVIORS, BUSY_ENTER_FIELD, CONVERSATION_SETTINGS_NAMESPACE, ComposerBlockRegistry,
    ComposerSubmissionPolicy, ComposerSubmitGesture, ConversationHostConfig, ConversationSettings,
    ConversationSettingsConfigurator, ConversationSettingsForm, DEFAULT_BUSY_ENTER_BEHAVIOR,
    ProductAnalyticsSink, apply_conversation_settings, decode_conversation_host_config,
    decode_conversation_settings, report_message_submission, resolve_submit_mode,
};
pub use prompt::{
    serialize_draft_prompt_async, serialize_draft_prompt_with, serialize_reference_free_draft,
};
pub use registries::{
    ConversationDefinitionRegistry, ConversationEventDefinition, ConversationEventRegistry,
    ConversationEventRoute, ConversationGroupRegistry, ConversationInteractionRegistry,
    ConversationMatchResult, ConversationMatchRole, ConversationViewRegistry, EffectScope,
    LocalEffectScope, RegistrationDisposer, TargetedDefinition, TextInteractionDefinition,
    TextInteractionGesture, TextInteractionRequest, UserTextEvaluator, UserTextRegistry,
};
pub use shortcut::{EscapeKeyEvent, EscapeSessionBinding, EscapeShortcut, EscapeTargetFacts};
pub use stop::{StopSequence, StopTarget};
