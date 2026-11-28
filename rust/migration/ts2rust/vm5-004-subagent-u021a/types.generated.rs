// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/subagent/subagent/src/activation.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ActivationBase {
    #[serde(rename = "releaseSlot")]
    pub release_slot: Void,
    #[serde(rename = "childId")]
    pub child_id: SessionId,
    #[serde(rename = "runId")]
    pub run_id: SubagentRunId,
    pub provider: String,
    pub root: Agent,
    pub ancestors: Vec<SessionId>,
    pub path: Option<String>,
    pub delivery: String,
    pub result: PromiseWithResolvers,
    pub closing: (),
    pub accepted: bool,
}


// source: packages/subagent/subagent/src/activation.ts
pub type ActivationResource = ReadonlyKindLocalReadonlyHandleAgentHandleReadonlyOutputStartSessionLogOffsetReadonlyStructuredStructuredAttachmentUndefinedLatestLiveFailureNotSupersededByALaterCommittedTurnEndingFailureAtSessionLogOffsetUndefinedRenewedWhenLocalSettlementMustRecheckInputPokePromiseWithResolvers;


// source: packages/subagent/subagent/src/activation.ts
pub type Activation = ActivationBaseActivationResource;


// source: packages/subagent/subagent/src/activation.ts
pub type LocalActivation = Extract;


// source: packages/subagent/subagent/src/catalog.ts
pub type KnownCatalogMode = ReadonlyModeOneShotReadonlyLabelStringReadonlyModeContinuableReadonlyLabelString;


// source: packages/subagent/subagent/src/catalog.ts
pub type SubagentCatalogEvent = ReadonlyChildIdSessionIdReadonlyChildCreatedAtNumberReadonlyVersion0KnownCatalogModeReadonlyVersion1KnownCatalogModeReadonlyModeUnknownReadonlyLabelStringReadonlyVersion2ReadonlyModeExternalReadonlyLabelStringReadonlyVersion3ReadonlyNameStringReadonlyModeContinuableReadonlyLabelStringReadonlyModeExternalReadonlyLabelString;


// source: packages/subagent/subagent/src/catalog.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentCatalogState {
    #[serde(rename = "inheritedEventCount")]
    pub inherited_event_count: SessionLogOffset,
    pub head: Option<ChunkedList>,
}


// source: packages/subagent/subagent/src/child-agent.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ChildComposition {
    #[serde(rename = "agentPreset")]
    pub agent_preset: Option<String>,
    pub persona: Option<String>,
    #[serde(rename = "toolFilter")]
    pub tool_filter: Option<ToolRestriction>,
}


// source: packages/subagent/subagent/src/child-agent.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DelegatedPolicyOverrides {
    #[serde(rename = "permissionPreset")]
    pub permission_preset: Option<String>,
    #[serde(rename = "sandboxMode")]
    pub sandbox_mode: Option<SandboxMode>,
    #[serde(rename = "approvalPolicy")]
    pub approval_policy: Option<String>,
}


// source: packages/subagent/subagent/src/continuation-messages.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AgentMessageSource {
    pub kind: String,
    pub form: String,
    #[serde(rename = "senderSessionId")]
    pub sender_session_id: SessionId,
}


// source: packages/subagent/subagent/src/continuation-messages.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentSettledMessageSource {
    pub kind: String,
    pub form: String,
    pub summary: String,
    #[serde(rename = "stopReason")]
    pub stop_reason: Option<SubagentResultStopReason>,
    #[serde(rename = "senderSessionId")]
    pub sender_session_id: SessionId,
}


// source: packages/subagent/subagent/src/control-types.ts
pub type SubagentPromptRequestId = Branded;


// source: packages/subagent/subagent/src/control-types.ts
pub type SubagentCatalogRow = TheDurableChildSessionIdStableAcrossActivationsReadonlyIdSessionIdWhetherRecursiveCatalogListingObservedAResidentSessionThisDoesNotEncodeADurableOutcomeOrGuaranteeContinuationDeliveryReadonlyActivityRunningInactiveKnownSubagentCatalogFields;


// source: packages/subagent/subagent/src/control-types.ts
pub type SubagentListEntry = SubagentCatalogRowReadonlyKindChildWhetherTheChildCatalogContainsADirectChildReadonlyHasChildrenBooleanReadonlyKindDiagnosticTheCandidateSSessionIdReadonlyIdSessionIdCorruptMeansTheChildCatalogReadFoundInvalidOrConflictingSessionDataUnavailableMeansItCouldNotBeReadEitherFailureStopsThatBranchUnsupportedMeansTheParentCatalogRecordsAnUnknownChildModeItsReadableCatalogIsStillTraversedReadonlyReasonCorruptUnsupportedUnavailable;


// source: packages/subagent/subagent/src/control-types.ts
pub type SubagentAddress = ReadonlyParentSessionIdSessionIdReadonlyChildSessionIdSessionIdReadonlyModeOneShotReadonlyModeContinuableReadonlyModeUnknown;


// source: packages/subagent/subagent/src/control-types.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum SubagentDelivery {
    #[serde(rename = "queue")]
    Queue,
    #[serde(rename = "steer")]
    Steer,
}


// source: packages/subagent/subagent/src/control-types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentPromptRequest {
    #[serde(rename = "requestId")]
    pub request_id: SubagentPromptRequestId,
    #[serde(rename = "childSessionId")]
    pub child_session_id: SessionId,
    pub delivery: SubagentDelivery,
    pub content: Vec<PromptContentPart>,
    #[serde(rename = "clientTimeZone")]
    pub client_time_zone: Option<String>,
}


// source: packages/subagent/subagent/src/control-types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentPromptReceipt {
    #[serde(rename = "messageId")]
    pub message_id: MessageId,
}


// source: packages/subagent/subagent/src/control-types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentInterruptReceipt {
    pub accepted: True,
}


// source: packages/subagent/subagent/src/descriptor.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentDescriptorBase {
    pub version: f64,
    pub mode: String,
    pub provider: String,
}


// source: packages/subagent/subagent/src/descriptor.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OneShotSubagentDescriptorData {
    pub mode: String,
    pub label: Option<String>,
}


// source: packages/subagent/subagent/src/descriptor.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ContinuableSubagentDescriptorData {
    pub mode: String,
    pub label: String,
    #[serde(rename = "agentProvider")]
    pub agent_provider: Option<String>,
    #[serde(rename = "agentModel")]
    pub agent_model: Option<String>,
    #[serde(rename = "agentReasoningEffort")]
    pub agent_reasoning_effort: Option<ReasoningEffortId>,
    pub persona: Option<String>,
    #[serde(rename = "toolFilter")]
    pub tool_filter: Option<ToolRestriction>,
}


// source: packages/subagent/subagent/src/descriptor.ts
pub type SubagentDescriptorData = OneShotSubagentDescriptorDataContinuableSubagentDescriptorData;


// source: packages/subagent/subagent/src/descriptor.ts
pub type ContinuableSubagentDescriptorInput = Omit;


// source: packages/subagent/subagent/src/error.ts
pub type SubagentErrorCode = UNSUPPORTEDCAPABILITYAProviderWithTheSameNameIsAlreadyRegisteredDUPLICATEPROVIDERNoSubagentProviderIsRegisteredUnderTheRequestedNameNOPROVIDERTheProviderWasRemovedOrReplacedWhileADelegationWasStartingRetryAgainstTheCurrentRegistrationPROVIDERCHANGEDAChildPresetWasSelectedButTheAgentPresetsServiceIsAbsentPRESETUNAVAILABLETheToolInstanceExposesNoAgentPresetChoicePRESETSELECTIONDISABLEDTheSelectedAgentPresetIsOutsideTheToolSAllowlistPRESETNOTALLOWEDTheToolInstanceDoesNotAcceptChildModelSelectionMODELSELECTIONDISABLEDTheEnabledHostModelSelectionSettingHasInvalidRoutesCorrectTheSettingBeforeRetryingINVALIDMODELSELECTIONSETTINGSTheCurrentHostModelSelectionSettingDoesNotAuthorizeTheRequestedChildProviderOrRouteMODELROUTENOTALLOWEDTheRequestedLLMProviderIsNotRegisteredWithTheLLMRuntimeLLMPROVIDERNOTFOUNDTheChildSTargetModelCannotAcceptImageInputMODELDOESNOTSUPPORTIMAGESStartingTheChildWouldExceedTheRequestedDelegationDepthThrownAsSubagentDepthErrorDEPTHEXCEEDEDARuntimeDelegationDepthIsNotANonNegativeSafeIntegerINVALIDDEPTHAnOutOfProcessChildSWorkingDirectoryIsRelativeOrNotEnterableINVALIDCWDALocalChildCannotStartBecauseTheWorkingDirectoryServiceIsAbsentWORKINGDIRECTORYUNAVAILABLETheCallerIsNotTheExactLiveAgentOrDoesNotOwnTheTargetInItsSubagentTreeUNAUTHORIZEDTheTreeSActivationCapacityIsExhaustedACTIVATIONLIMITREACHEDTheTargetActivationIsClosingACTIVATIONCLOSINGReleasingAnActivationSResourcesFailedACTIVATIONTEARDOWNFAILEDAChildWithTheSameSessionIdAlreadyExistsDUPLICATECHILDTheSubagentTreeIsDrainingAndAdmitsNoNewWorkDRAININGTheChildAcceptsNoMoreInputAfterItsStructuredResultINPUTCLOSEDStructuredOutputWasCalledWhileAcceptedInputIsStillPendingSTRUCTUREDOUTPUTPENDINGINPUTTheOperationWasCancelledByItsCallerCANCELLEDAColdChildCannotBeRestoredFromItsPersistedStateNOTRESUMABLETheChildWasNotStartedAsContinuableAndAcceptsNoFollowUpNOTCONTINUABLEContinuationNeedsTheAgentRuntimeOrALiveTreeRootThatIsAbsentCONTINUATIONUNAVAILABLEContinuationNeedsSessionPersistenceThatIsAbsentOrFailedPERSISTENCEUNAVAILABLEARequestedAgentNameDoesNotSatisfyTheNamingRuleINVALIDAGENTNAMEARequestedAgentNameIsAlreadyUsedByASiblingDUPLICATEAGENTNAMEAnAgentPathNamesNoMemberOfTheTreeAGENTNAMENOTFOUNDListingChildrenNeedsTheSessionQueryServiceSUBAGENTCONTROLQUERYUNAVAILABLEListingChildrenNeedsTheSessionProjectionServiceSUBAGENTCONTROLPROJECTIONSUNAVAILABLEListingChildrenNeedsTheSessionStoreSUBAGENTCONTROLSESSIONSTOREUNAVAILABLE;


// source: packages/subagent/subagent/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct BrowserPromptSource {
    pub kind: String,
    #[serde(rename = "rpcId")]
    pub rpc_id: SubagentPromptRequestId,
    #[serde(rename = "clientTimeZone")]
    pub client_time_zone: Option<String>,
    pub principal: Option<Principal>,
}


// source: packages/subagent/subagent/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Config {
    #[serde(rename = "maxActiveSubagents")]
    pub max_active_subagents: Volatile,
    #[serde(rename = "maxDepth")]
    pub max_depth: Volatile,
}


// source: packages/subagent/subagent/src/lifecycle.ts
pub type LifecycleEmitter = serde_json::Value;


// source: packages/subagent/subagent/src/list-children.ts
pub type SubagentDescendantListEntry = SubagentListEntryParentWhoseCatalogContainsThisChildReadonlyParentIdSessionIdEdgeDistanceFromTheRequestedRootDirectChildrenAre1ReadonlyDepthNumberSlashSeparatedNamesFromTheRequestedRootAbsentWhenThisChildOrAnAncestorBelowTheRootHasNoNameReadonlyPathString;


// source: packages/subagent/subagent/src/manager.ts
pub type ChildDeliveryOptions = serde_json::Value;


// source: packages/subagent/subagent/src/manager.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentHost {
    #[serde(rename = "emitLifecycle")]
    pub emit_lifecycle: LifecycleEmitter,
}


// source: packages/subagent/subagent/src/manager.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct MaterializeBase {
    pub provider: String,
    pub root: Agent,
    pub ancestors: Vec<SessionId>,
    pub path: Option<String>,
    pub signal: AbortSignal,
    pub delivery: Option<String>,
}


// source: packages/subagent/subagent/src/manager.ts
pub type MaterializeInputs = MaterializeBaseKindLocalChildIdSessionIdCreationInputsAbsentForAColdResumeWhichLoadsThePersistedSessionIncludingTheDelegationPolicyEventsAFreshCreationSeededSoAResumeNeverReCapturesTheParentSPolicyCreateLiveCreatorUsedOnlyWhileEstablishingTheChildParentAgentAbsoluteInitialDirectoryCapturedBeforeProviderPreparationCwdStringSeedReadonlySessionEventUndefinedMetaNonNullable;


// source: packages/subagent/subagent/src/manager.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Materialization {
    pub root: Agent,
    pub settled: (),
    pub controller: AbortController,
}


// source: packages/subagent/subagent/src/manager.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum SettlementState {
    #[serde(rename = "closed")]
    Closed,
    #[serde(rename = "retry")]
    Retry,
    #[serde(rename = "wait")]
    Wait,
    #[serde(rename = "ready")]
    Ready,
}


// source: packages/subagent/subagent/src/manager.ts
pub type SettlementAttempt = Exclude;


// source: packages/subagent/subagent/src/names.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SiblingNameReservation {
    pub name: String,
}


// source: packages/subagent/subagent/src/out-of-process.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RunResultSettlement {
    pub attempt: Promise,
    #[serde(rename = "collectOutput")]
    pub collect_output: Vec<ReadonlyContentBlock>,
    #[serde(rename = "collectDiagnostic")]
    pub collect_diagnostic: Option<StringUndefined>,
    pub cancelled: Boolean,
    #[serde(rename = "onError")]
    pub on_error: Option<ErrorErrorStopReasonSubagentStopReasonVoid>,
    pub signal: AbortSignal,
    #[serde(rename = "onAbort")]
    pub on_abort: Void,
}


// source: packages/subagent/subagent/src/out-of-process.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubprocessRunHandleParts {
    pub id: SubagentRunId,
    pub result: SubagentResult,
    pub signal: AbortSignal,
    #[serde(rename = "onAbort")]
    pub on_abort: Void,
    #[serde(rename = "requestCancel")]
    pub request_cancel: Void,
    pub teardown: Promise,
}


// source: packages/subagent/subagent/src/projection-types.ts
pub type KnownSubagentCatalogFields = ATerminalOneShotChildReadonlyModeOneShotOptionalDurableCreationLabelFromTheParentCatalogReadonlyLabelStringAnExternalExecutionWithoutALocalChildSessionReadonlyModeExternalOptionalDurableCreationLabelFromTheParentCatalogReadonlyLabelStringNameUniqueAmongTheParentSChildrenAbsentOnHistoricalEntriesReadonlyNameStringAResumableConversationReadonlyModeContinuableDurableCreationLabelFromTheParentCatalogReadonlyLabelStringNameUniqueAmongTheParentSChildrenAbsentOnHistoricalEntriesReadonlyNameString;


// source: packages/subagent/subagent/src/projection-types.ts
pub type SubagentCatalogEntry = ReadonlyIdSessionIdReadonlyCreatedAtNumberKnownSubagentCatalogFieldsReadonlyModeUnknownReadonlyLabelString;


// source: packages/subagent/subagent/src/projection-types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentTimingProjection {
    #[serde(rename = "settledMs")]
    pub settled_ms: f64,
    pub active: Option<serde_json::Value>,
    #[serde(rename = "lastTurnCompleted")]
    pub last_turn_completed: Option<bool>,
}


// source: packages/subagent/subagent/src/projection-types.ts
pub type SubagentIdentityProjection = ATerminalOneShotChildModeOneShotOptionalDurableCreationLabelFromTheChildSDescriptorLabelStringSeqOfTheSubagentDescriptorEventThisIdentityWasFoldedFromSessionIsOwnSeqSeqProvesTheIdentityComesFromTheChildSOWNLogSuffixWhereADescriptorIsImmutableOnceAppendedAndNotFromAForkSeedSReplayedAncestorDescriptorSeqSessionSeqAResumableConversationModeContinuableDurableCreationLabelFromTheChildSDescriptorLabelStringSeqOfTheFoldedDescriptorEventSeeTheOneShotArmForTheOwnSuffixProofSeqSessionSeq;


// source: packages/subagent/subagent/src/projection.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TimingState {
    #[serde(rename = "settledMs")]
    pub settled_ms: f64,
    pub active: Option<serde_json::Value>,
    #[serde(rename = "pendingTurnStart")]
    pub pending_turn_start: Option<f64>,
    #[serde(rename = "descriptorSeen")]
    pub descriptor_seen: bool,
    #[serde(rename = "lastTurnCompleted")]
    pub last_turn_completed: Option<bool>,
}


// source: packages/subagent/subagent/src/projection.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct IdentityState {
    pub identity: Option<SubagentIdentityProjection>,
}


// source: packages/subagent/subagent/src/structured.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct StructuredAttachment {

}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentCapacity {
    pub running: f64,
    pub limit: f64,
}


// source: packages/subagent/subagent/src/types.ts
pub type SubagentRunId = Branded;


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentActivationSpec {
    pub provider: String,
    pub label: String,
    pub name: Option<String>,
    #[serde(rename = "childId")]
    pub child_id: Option<SessionId>,
    pub signal: AbortSignal,
    pub delivery: String,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentActivation {
    #[serde(rename = "childId")]
    pub child_id: SessionId,
    pub name: String,
    #[serde(rename = "messageId")]
    pub message_id: Option<MessageId>,
    pub result: SubagentResult,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentMemberNames {
    pub self: String,
    pub parent: Option<String>,
}


// source: packages/subagent/subagent/src/types.ts
pub type SubagentInterruptAuthority = ReadonlyKindUserReadonlyKindAncestorReadonlyAgentAgent;


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentSendMessageOptions {
    pub signal: AbortSignal,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentRunInfo {
    #[serde(rename = "runId")]
    pub run_id: SubagentRunId,
    pub provider: String,
    #[serde(rename = "parentSessionId")]
    pub parent_session_id: SessionId,
    pub id: SessionId,
    pub local: bool,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentRunEndInfo {
    #[serde(rename = "stopReason")]
    pub stop_reason: SubagentResultStopReason,
    #[serde(rename = "lastAssistantMessage")]
    pub last_assistant_message: Option<Vec<ContentBlock>>,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentCapabilities {
    #[serde(rename = "agentOptions")]
    pub agent_options: bool,
    #[serde(rename = "agentPreset")]
    pub agent_preset: bool,
    #[serde(rename = "outputSchema")]
    pub output_schema: bool,
    #[serde(rename = "depthLimit")]
    pub depth_limit: bool,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentStartRequest {
    pub cwd: Option<String>,
    #[serde(rename = "agentPreset")]
    pub agent_preset: Option<String>,
    pub label: Option<String>,
    pub prompt: Vec<ContentBlock>,
    pub parent: Agent,
    pub signal: AbortSignal,
    #[serde(rename = "agentOptions")]
    pub agent_options: Option<AgentOptions>,
    #[serde(rename = "outputSchema")]
    pub output_schema: Option<ObjectJsonSchema>,
    #[serde(rename = "maxDepth")]
    pub max_depth: Option<f64>,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ResolvedSubagentStartRequest {
    pub cwd: String,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ContinuableCreateRequest {
    pub cwd: String,
    #[serde(rename = "sessionId")]
    pub session_id: SessionId,
    pub parent: Agent,
    pub signal: AbortSignal,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ContinuableCreateSpec {
    pub seed: Option<Vec<SessionEvent>>,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentStopReasonMap {
    pub completed: String,
    pub aborted: String,
    pub error: String,
    #[serde(rename = "'max-tokens'")]
    pub max_tokens: String,
    pub refusal: String,
}


// source: packages/subagent/subagent/src/types.ts
pub type SubagentStopReason = SubagentStopReasonMapKeyofSubagentStopReasonMap;


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentResult {
    pub output: Vec<ContentBlock>,
    pub structured: Option<serde_json::Value>,
    pub diagnostic: Option<String>,
    #[serde(rename = "stopReason")]
    pub stop_reason: SubagentStopReason,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentRun {
    pub id: SessionId,
    pub result: SubagentResult,
}


// source: packages/subagent/subagent/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentProvider {
    pub name: String,
    pub capabilities: SubagentCapabilities,
    #[serde(rename = "inheritsParentContext")]
    pub inherits_parent_context: bool,
    #[serde(rename = "agentRouteDefaults")]
    pub agent_route_defaults: Option<Readonly>,
}
