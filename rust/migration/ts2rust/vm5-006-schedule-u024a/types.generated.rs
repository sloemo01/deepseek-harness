// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/schedule/schedule/src/domain.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RecurringOccurrence {
    #[serde(rename = "occurrenceAt")]
    pub occurrence_at: String,
    #[serde(rename = "nextScheduledAt")]
    pub next_scheduled_at: Option<String>,
}


// source: packages/schedule/schedule/src/domain.ts
pub type EveryOccurrenceInput = Pick;


// source: packages/schedule/schedule/src/domain.ts
pub type WeekdayMatch = DateTemporalPlainDateBoolean;


// source: packages/schedule/schedule/src/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Config {
    #[serde(rename = "deliveryHistoryDays")]
    pub delivery_history_days: Option<f64>,
    #[serde(rename = "deliveryHistoryRecords")]
    pub delivery_history_records: Option<f64>,
    #[serde(rename = "newSessionIntervalSeconds")]
    pub new_session_interval_seconds: Option<f64>,
}


// source: packages/schedule/schedule/src/index.ts
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum ScheduleChangeKind {
    #[serde(rename = "created")]
    Created,
    #[serde(rename = "updated")]
    Updated,
    #[serde(rename = "deleted")]
    Deleted,
}


// source: packages/schedule/schedule/src/runtime.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleRuntimeLimits {
    pub retention: DeliveryRetentionBounds,
    #[serde(rename = "newSessionIntervalMs")]
    pub new_session_interval_ms: f64,
}


// source: packages/schedule/schedule/src/runtime.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DeliveryTarget {
    #[serde(rename = "sessionId")]
    pub session_id: SessionIdType,
    pub agent: Agent,
}


// source: packages/schedule/schedule/src/runtime.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SentReminder {
    #[serde(rename = "messageId")]
    pub message_id: ScheduleDeliveryReceiptMessageId,
    #[serde(rename = "deliveredAt")]
    pub delivered_at: String,
    pub execution: (),
}


// source: packages/schedule/schedule/src/storage.ts
pub type ScheduleTask = ZInfer;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleId = Branded;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AfterScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "afterSeconds")]
    pub after_seconds: f64,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct AtScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct EveryScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "everySeconds")]
    pub every_seconds: f64,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DailyScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct WeeklyScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    pub weekdays: Vec<f64>,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CronScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub expression: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DailyInput {
    pub time: String,
    pub time_zone: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct WeeklyInput {
    pub time: String,
    pub time_zone: String,
    pub weekdays: Vec<f64>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CronInput {
    pub expression: String,
    pub time_zone: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LocalAtInput {
    pub date: String,
    pub time: String,
    pub time_zone: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type AtInput = StringLocalAtInput;


// source: packages/schedule/schedule/src/types.ts
pub type OneShotScheduleRecord = AfterScheduleRecordAtScheduleRecord;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LegacyAfterScheduleRecord {
    pub title: Option<String>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LegacyAtScheduleRecord {
    pub title: Option<String>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LegacyEveryScheduleRecord {
    pub title: Option<String>,
}


// source: packages/schedule/schedule/src/types.ts
pub type LegacyScheduleRecord = LegacyAfterScheduleRecordLegacyAtScheduleRecordLegacyEveryScheduleRecord;


// source: packages/schedule/schedule/src/types.ts
pub type RecurringScheduleRecord = EveryScheduleRecordDailyScheduleRecordWeeklyScheduleRecordCronScheduleRecordRRuleScheduleRecord;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleCreateChange {
    pub version: 1,
    pub operation: String,
    pub schedule: LegacyScheduleRecord,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeleteChange {
    pub version: 1,
    pub operation: String,
    pub id: ScheduleId,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct OneShotScheduleDispatchChange {
    pub version: 1,
    pub operation: String,
    pub id: ScheduleId,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct EveryScheduleDispatchChange {
    pub version: 1,
    pub operation: String,
    pub id: ScheduleId,
    #[serde(rename = "acceptedAt")]
    pub accepted_at: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleDispatchChange = OneShotScheduleDispatchChangeEveryScheduleDispatchChange;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleChange = ScheduleCreateChangeScheduleDeleteChangeScheduleDispatchChange;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InvalidPromptError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InvalidSelectorError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InvalidRuleError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InvalidTimeZoneError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct NotFutureError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct TimeOutOfRangeError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FrequencyTooHighError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SubagentSessionError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct InternalScheduleError {
    pub code: String,
    pub message: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleToolError = InvalidPromptErrorInvalidSelectorErrorInvalidRuleErrorInvalidTimeZoneErrorNotFutureErrorTimeOutOfRangeErrorFrequencyTooHighErrorSubagentSessionErrorInternalScheduleError;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleInputErrorCode = Exclude;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleDeleteResult = ReadonlyIdScheduleIdReadonlyDeletedTrueReadonlyIdScheduleIdReadonlyDeletedFalseReadonlyCodeScheduleNotFound;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DeliveryRetentionBounds {
    pub days: f64,
    pub records: f64,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RRuleScheduleRecord {
    pub kind: String,
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    pub rrule: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleRecord = OneShotScheduleRecordRecurringScheduleRecord;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleTiming = ReadonlyKindAfterReadonlyAfterSecondsNumberReadonlyKindAtReadonlyAtAtInputReadonlyKindEveryReadonlyEverySecondsNumberReadonlyKindDailyReadonlyDailyDailyInputReadonlyKindWeeklyReadonlyWeeklyWeeklyInputReadonlyKindCronReadonlyCronCronInputReadonlyKindRruleReadonlyRruleString;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleSessionCreateSpec {
    pub cwd: Option<String>,
    #[serde(rename = "agentPreset")]
    pub agent_preset: Option<String>,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleTarget = EveryOccurrenceGoesToOneExistingSessionReadonlyKindSessionSessionThatReceivesEachDeliveryReadonlySessionIdSessionIdTheFirstDeliveryCreatesOneSessionLaterDeliveriesGoToThatSessionReadonlyKindNewOnceReservedAtCreationTheFirstDeliveryCreatesItAndTheTargetBecomesSessionReadonlySessionIdSessionIdValuesUsedToCreateTheReservedSessionReadonlyCreateScheduleSessionCreateSpecEveryDeliveryCreatesAFreshSessionReadonlyKindNewValuesUsedToCreateEachSessionReadonlyCreateScheduleSessionCreateSpec;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleTargetRequest = DeliverToOneExistingSessionThatIsNotADelegatedChildReadonlyKindSessionExistingSessionThatReceivesEachDeliveryReadonlySessionIdSessionIdCreateOneSessionAtTheFirstDeliveryReadonlyKindNewOnceCreationValuesOmissionUsesTheHostDefaultsReadonlyCreateScheduleSessionCreateSpecCreateAFreshSessionAtEachDeliveryReadonlyKindNewCreationValuesOmissionUsesTheHostDefaultsReadonlyCreateScheduleSessionCreateSpec;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeliveryReceipt {
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
    #[serde(rename = "deliveredAt")]
    pub delivered_at: String,
    #[serde(rename = "messageId")]
    pub message_id: MessageId,
    #[serde(rename = "targetSessionId")]
    pub target_session_id: SessionId,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeliveryRecord {
    pub prompt: Option<String>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeliveryHistoryRequest {
    pub id: ScheduleId,
    pub limit: f64,
    pub before: Option<MessageId>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeliveryHistoryPage {
    pub id: ScheduleId,
    pub records: Vec<ScheduleDeliveryRecord>,
    #[serde(rename = "earlierRecordsUnavailable")]
    pub earlier_records_unavailable: bool,
    #[serde(rename = "earlierRecordsPruned")]
    pub earlier_records_pruned: bool,
    pub retention: DeliveryRetentionBounds,
    #[serde(rename = "nextBefore")]
    pub next_before: Option<MessageId>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeliveryHistoryMiss {
    pub id: ScheduleId,
    pub code: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleDeliveryHistoryResult = ScheduleDeliveryHistoryPageScheduleDeliveryHistoryMiss;


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleCatalogEntry = ScheduleRecordDestinationOfTheNextDeliveryReadonlyTargetScheduleTargetSessionsToldAboutLaterChangesWhileTheirAgentIsLiveTheCreatingAndEditingAgentSessionsAndEachExistingOrReservedTargetSessionSessionsCreatedByANewTargetAreExcludedReadonlyInvolvedSessionIdsSessionIdOnlyActiveTasksHaveATimerObligationPausedAndEndedTasksStayVisibleReadonlyStatusActivePausedEndedCanonicalUTCCreationTimeReadonlyCreatedAtStringCanonicalUTCTimeOfTheLatestStoredChangeEditorsSendItBackAsExpectedUpdatedAtReadonlyUpdatedAtStringTheLatestDeliveryIsQueuedOrRunningInItsReusedTargetSessionANewTargetWhoseDeliveriesRunBesideOneAnotherNeverSetsItReadonlyExecutionActiveTrueEndOfTheMinimumDeliveryIntervalPresentWhileItRemainsInTheFutureReadonlyDeliveryFloorEndsAtStringMostRecentDurablyAcknowledgedInboxDeliveryWhenAvailableReadonlyLastDeliveryScheduleDeliveryReceipt;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleCreateRequest {
    pub title: String,
    pub prompt: String,
    pub timing: ScheduleTiming,
    pub target: Option<ScheduleTargetRequest>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleListRequest {
    pub active: Option<bool>,
    pub limit: Option<f64>,
    pub offset: Option<f64>,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleListResult {
    pub items: Vec<ScheduleCatalogEntry>,
    pub shown: f64,
    pub total: f64,
    pub limit: f64,
    pub offset: f64,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleViewRequest {
    pub id: ScheduleId,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleNotFoundResult {
    pub id: ScheduleId,
    pub code: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleViewResult = ScheduleCatalogEntryScheduleNotFoundResult;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SchedulePatch {
    pub title: Option<String>,
    pub prompt: Option<String>,
    pub timing: Option<ScheduleTiming>,
    pub target: Option<ScheduleTargetRequest>,
    pub active: Option<bool>,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleEditRequest = TaskToChangeReadonlyIdScheduleIdApplyPatchAsOneAtomicChangeReadonlyActionUpdateFieldsToChangeAtLeastOneMemberIsRequiredReadonlyPatchSchedulePatchUpdatedAtValueThatTheEditorReadADifferentStoredValueReturnsScheduleConflictReadonlyExpectedUpdatedAtStringNullTaskToRemoveReadonlyIdScheduleIdRemoveTheTaskAndItsSavedDeliveriesReadonlyActionDeleteUpdatedAtValueThatTheEditorReadADifferentStoredValueReturnsScheduleConflictReadonlyExpectedUpdatedAtStringNull;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleConflictResult {
    pub id: ScheduleId,
    pub code: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleEditResult = ScheduleCatalogEntryExtract;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleRunRequest {
    pub id: ScheduleId,
}


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleExecutionPendingResult {
    pub id: ScheduleId,
    pub code: String,
}


// source: packages/schedule/schedule/src/types.ts
pub type ScheduleRunResult = ScheduleCatalogEntryScheduleNotFoundResultScheduleExecutionPendingResult;


// source: packages/schedule/schedule/src/types.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ScheduleDeleteInactiveResult {
    pub deleted: f64,
}
