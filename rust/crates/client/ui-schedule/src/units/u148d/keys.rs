//! Typed key domain of the `schedule.manager` namespace.

/// One key of the task-manager dictionary (`TaskManagerKey`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TaskManagerKey {
    /// `host.create`.
    HostCreate,
    /// `host.createMethod`.
    HostCreateMethod,
    /// `host.chatCreate`.
    HostChatCreate,
    /// `host.createPrompt`.
    HostCreatePrompt,
    /// `host.manualCreate`.
    HostManualCreate,
    /// `host.closeCreate`.
    HostCloseCreate,
    /// `host.creating`.
    HostCreating,
    /// `host.createError`.
    HostCreateError,
    /// `host.notFuture`.
    HostNotFuture,
    /// `host.invalidRule`.
    HostInvalidRule,
    /// `host.target`.
    HostTarget,
    /// `host.targetNewOnce`.
    HostTargetNewOnce,
    /// `host.targetNew`.
    HostTargetNew,
    /// `host.latestConversation`.
    HostLatestConversation,
    /// `host.currentConversation`.
    HostCurrentConversation,
    /// `host.targetNewOnceHelp`.
    HostTargetNewOnceHelp,
    /// `host.targetNewHelp`.
    HostTargetNewHelp,
    /// `host.project`.
    HostProject,
    /// `host.defaultProject`.
    HostDefaultProject,
    /// `host.ungrouped`.
    HostUngrouped,
    /// `host.interval`.
    HostInterval,
    /// `host.monthDay`.
    HostMonthDay,
    /// `host.customRule`.
    HostCustomRule,
    /// `host.newSessionInterval`.
    HostNewSessionInterval,
    /// `host.limitsLoading`.
    HostLimitsLoading,
    /// `host.limitsError`.
    HostLimitsError,
    /// `host.pause`.
    HostPause,
    /// `host.resume`.
    HostResume,
    /// `host.run`.
    HostRun,
    /// `host.runAfterInterval`.
    HostRunAfterInterval,
    /// `host.saveError`.
    HostSaveError,
    /// `host.conflict`.
    HostConflict,
    /// `host.reapply`.
    HostReapply,
    /// `host.runError`.
    HostRunError,
    /// `host.executionPending`.
    HostExecutionPending,
    /// `host.executionActive`.
    HostExecutionActive,
    /// `host.sessionAfterFirstRun`.
    HostSessionAfterFirstRun,
    /// `status.paused`.
    StatusPaused,
    /// `status.ended`.
    StatusEnded,
    /// `host.openDeliverySession`.
    HostOpenDeliverySession,
    /// `host.frequency.monthly`.
    HostFrequencyMonthly,
    /// `host.frequency.advanced`.
    HostFrequencyAdvanced,
    /// `panel`.
    Panel,
    /// `title`.
    Title,
    /// `new.action`.
    NewAction,
    /// `list.label`.
    ListLabel,
    /// `list.nextPrefix`.
    ListNextPrefix,
    /// `list.loading`.
    ListLoading,
    /// `list.error`.
    ListError,
    /// `list.retry`.
    ListRetry,
    /// `list.empty`.
    ListEmpty,
    /// `list.emptyActive`.
    ListEmptyActive,
    /// `list.emptyPaused`.
    ListEmptyPaused,
    /// `list.emptyInactive`.
    ListEmptyInactive,
    /// `list.noMatches`.
    ListNoMatches,
    /// `search.label`.
    SearchLabel,
    /// `search.placeholder`.
    SearchPlaceholder,
    /// `search.clear`.
    SearchClear,
    /// `empty.action`.
    EmptyAction,
    /// `statusFilter.label`.
    StatusFilterLabel,
    /// `statusFilter.all`.
    StatusFilterAll,
    /// `status.active`.
    StatusActive,
    /// `detail.label`.
    DetailLabel,
    /// `detail.close`.
    DetailClose,
    /// `detail.more`.
    DetailMore,
    /// `detail.nextRun`.
    DetailNextRun,
    /// `detail.tabs`.
    DetailTabs,
    /// `detail.rule`.
    DetailRule,
    /// `detail.records`.
    DetailRecords,
    /// `delivery.empty`.
    DeliveryEmpty,
    /// `delivery.loading`.
    DeliveryLoading,
    /// `delivery.error`.
    DeliveryError,
    /// `delivery.notFound`.
    DeliveryNotFound,
    /// `delivery.cursorError`.
    DeliveryCursorError,
    /// `delivery.retry`.
    DeliveryRetry,
    /// `delivery.refresh`.
    DeliveryRefresh,
    /// `delivery.loadMore`.
    DeliveryLoadMore,
    /// `delivery.expand`.
    DeliveryExpand,
    /// `delivery.collapse`.
    DeliveryCollapse,
    /// `delivery.pruned`.
    DeliveryPruned,
    /// `delivery.retention`.
    DeliveryRetention,
    /// `delivery.retentionBounds`.
    DeliveryRetentionBounds,
    /// `delivery.retentionExplanation`.
    DeliveryRetentionExplanation,
    /// `detail.name`.
    DetailName,
    /// `detail.namePlaceholder`.
    DetailNamePlaceholder,
    /// `detail.instruction`.
    DetailInstruction,
    /// `detail.instructionPlaceholder`.
    DetailInstructionPlaceholder,
    /// `detail.session`.
    DetailSession,
    /// `detail.openSession`.
    DetailOpenSession,
    /// `detail.openSessionTitle`.
    DetailOpenSessionTitle,
    /// `detail.sessionLoading`.
    DetailSessionLoading,
    /// `detail.sessionArchived`.
    DetailSessionArchived,
    /// `detail.sessionUnavailable`.
    DetailSessionUnavailable,
    /// `detail.missing`.
    DetailMissing,
    /// `delivery.label`.
    DeliveryLabel,
    /// `frequency.once`.
    FrequencyOnce,
    /// `frequency.every`.
    FrequencyEvery,
    /// `frequency.hostMonthly`.
    FrequencyHostMonthly,
    /// `frequency.hostDailyInterval`.
    FrequencyHostDailyInterval,
    /// `frequency.hostWeeklyInterval`.
    FrequencyHostWeeklyInterval,
    /// `frequency.hostMonthlyInterval`.
    FrequencyHostMonthlyInterval,
    /// `frequency.hostZone`.
    FrequencyHostZone,
    /// `frequency.hostCustom`.
    FrequencyHostCustom,
    /// `time.locale`.
    TimeLocale,
    /// `time.utcPrefix`.
    TimeUtcPrefix,
    /// `frequency.daily`.
    FrequencyDaily,
    /// `frequency.dailyLocal`.
    FrequencyDailyLocal,
    /// `frequency.weekly`.
    FrequencyWeekly,
    /// `frequency.weeklyLocal`.
    FrequencyWeeklyLocal,
    /// `frequency.cron`.
    FrequencyCron,
    /// `frequency.cronLocal`.
    FrequencyCronLocal,
    /// `frequency.cronRule`.
    FrequencyCronRule,
    /// `cron.list.join`.
    CronListJoin,
    /// `cron.part.join`.
    CronPartJoin,
    /// `cron.weekday.name`.
    CronWeekdayName,
    /// `cron.weekday.range`.
    CronWeekdayRange,
    /// `cron.months`.
    CronMonths,
    /// `cron.day.every`.
    CronDayEvery,
    /// `cron.day.weekdays`.
    CronDayWeekdays,
    /// `cron.day.monthDays`.
    CronDayMonthDays,
    /// `cron.day.both`.
    CronDayBoth,
    /// `cron.day.bothStarred`.
    CronDayBothStarred,
    /// `cron.hours.range`.
    CronHoursRange,
    /// `cron.hours.list`.
    CronHoursList,
    /// `cron.time.everyMinute`.
    CronTimeEveryMinute,
    /// `cron.time.everyMinutes`.
    CronTimeEveryMinutes,
    /// `cron.time.joinedEveryMinute`.
    CronTimeJoinedEveryMinute,
    /// `cron.time.joinedEveryMinutes`.
    CronTimeJoinedEveryMinutes,
    /// `cron.time.everyHour`.
    CronTimeEveryHour,
    /// `cron.time.joinedEveryHour`.
    CronTimeJoinedEveryHour,
    /// `cron.time.everyNHours`.
    CronTimeEveryNHours,
    /// `cron.time.joinedEveryNHours`.
    CronTimeJoinedEveryNHours,
    /// `cron.time.hourlyAt`.
    CronTimeHourlyAt,
    /// `cron.time.joinedHourlyAt`.
    CronTimeJoinedHourlyAt,
    /// `cron.time.hoursEveryMinute`.
    CronTimeHoursEveryMinute,
    /// `cron.time.hoursEveryMinutes`.
    CronTimeHoursEveryMinutes,
    /// `cron.time.at`.
    CronTimeAt,
    /// `cron.time.hoursAt`.
    CronTimeHoursAt,
    /// `frequency.weekday.join`.
    FrequencyWeekdayJoin,
    /// `frequency.weekday.1`.
    FrequencyWeekday1,
    /// `frequency.weekday.2`.
    FrequencyWeekday2,
    /// `frequency.weekday.3`.
    FrequencyWeekday3,
    /// `frequency.weekday.4`.
    FrequencyWeekday4,
    /// `frequency.weekday.5`.
    FrequencyWeekday5,
    /// `frequency.weekday.6`.
    FrequencyWeekday6,
    /// `frequency.weekday.7`.
    FrequencyWeekday7,
    /// `unit.day.one`.
    UnitDayOne,
    /// `unit.day.other`.
    UnitDayOther,
    /// `unit.hour.one`.
    UnitHourOne,
    /// `unit.hour.other`.
    UnitHourOther,
    /// `unit.minute.one`.
    UnitMinuteOne,
    /// `unit.minute.other`.
    UnitMinuteOther,
    /// `unit.second.one`.
    UnitSecondOne,
    /// `unit.second.other`.
    UnitSecondOther,
    /// `relative.now`.
    RelativeNow,
    /// `relative.future`.
    RelativeFuture,
    /// `relative.overdue`.
    RelativeOverdue,
    /// `recommend.heading`.
    RecommendHeading,
    /// `recommend.dailyBrief.title`.
    RecommendDailyBriefTitle,
    /// `recommend.dailyBrief.description`.
    RecommendDailyBriefDescription,
    /// `recommend.dailyBrief.schedule`.
    RecommendDailyBriefSchedule,
    /// `recommend.dailyBrief.prompt`.
    RecommendDailyBriefPrompt,
    /// `recommend.weeklyReview.title`.
    RecommendWeeklyReviewTitle,
    /// `recommend.weeklyReview.description`.
    RecommendWeeklyReviewDescription,
    /// `recommend.weeklyReview.schedule`.
    RecommendWeeklyReviewSchedule,
    /// `recommend.weeklyReview.prompt`.
    RecommendWeeklyReviewPrompt,
    /// `recommend.issueScan.title`.
    RecommendIssueScanTitle,
    /// `recommend.issueScan.description`.
    RecommendIssueScanDescription,
    /// `recommend.issueScan.schedule`.
    RecommendIssueScanSchedule,
    /// `recommend.issueScan.prompt`.
    RecommendIssueScanPrompt,
    /// `recommend.pluginCompat.title`.
    RecommendPluginCompatTitle,
    /// `recommend.pluginCompat.description`.
    RecommendPluginCompatDescription,
    /// `recommend.pluginCompat.schedule`.
    RecommendPluginCompatSchedule,
    /// `recommend.pluginCompat.prompt`.
    RecommendPluginCompatPrompt,
    /// `recommend.topicTracking.title`.
    RecommendTopicTrackingTitle,
    /// `recommend.topicTracking.description`.
    RecommendTopicTrackingDescription,
    /// `recommend.topicTracking.schedule`.
    RecommendTopicTrackingSchedule,
    /// `recommend.topicTracking.prompt`.
    RecommendTopicTrackingPrompt,
    /// `recommend.branchCleanup.title`.
    RecommendBranchCleanupTitle,
    /// `recommend.branchCleanup.description`.
    RecommendBranchCleanupDescription,
    /// `recommend.branchCleanup.schedule`.
    RecommendBranchCleanupSchedule,
    /// `recommend.branchCleanup.prompt`.
    RecommendBranchCleanupPrompt,
    /// `recommend.weather.title`.
    RecommendWeatherTitle,
    /// `recommend.weather.description`.
    RecommendWeatherDescription,
    /// `recommend.weather.schedule`.
    RecommendWeatherSchedule,
    /// `recommend.weather.prompt`.
    RecommendWeatherPrompt,
    /// `recommend.workout.title`.
    RecommendWorkoutTitle,
    /// `recommend.workout.description`.
    RecommendWorkoutDescription,
    /// `recommend.workout.schedule`.
    RecommendWorkoutSchedule,
    /// `recommend.workout.prompt`.
    RecommendWorkoutPrompt,
    /// `timing.date`.
    TimingDate,
    /// `timing.time`.
    TimingTime,
    /// `timing.hour`.
    TimingHour,
    /// `timing.minute`.
    TimingMinute,
    /// `timing.second`.
    TimingSecond,
    /// `timing.prevMonth`.
    TimingPrevMonth,
    /// `timing.nextMonth`.
    TimingNextMonth,
    /// `timing.zone`.
    TimingZone,
    /// `timing.zoneSearch`.
    TimingZoneSearch,
    /// `timing.zoneNoResults`.
    TimingZoneNoResults,
    /// `timing.intervalIncrease`.
    TimingIntervalIncrease,
    /// `timing.intervalDecrease`.
    TimingIntervalDecrease,
    /// `rule.title`.
    RuleTitle,
    /// `rule.repeat`.
    RuleRepeat,
    /// `rule.weekday`.
    RuleWeekday,
    /// `rule.weekdayOption`.
    RuleWeekdayOption,
    /// `rule.unsaved`.
    RuleUnsaved,
    /// `rule.save`.
    RuleSave,
    /// `rule.saving`.
    RuleSaving,
    /// `rule.invalid`.
    RuleInvalid,
    /// `rule.invalidTitle`.
    RuleInvalidTitle,
    /// `rule.invalidInterval`.
    RuleInvalidInterval,
    /// `rule.requiredWeekday`.
    RuleRequiredWeekday,
    /// `rule.invalidMonthDay`.
    RuleInvalidMonthDay,
    /// `rule.invalidTime`.
    RuleInvalidTime,
    /// `rule.invalidZone`.
    RuleInvalidZone,
    /// `rule.tooComplex`.
    RuleTooComplex,
    /// `rule.cancel`.
    RuleCancel,
    /// `rule.once`.
    RuleOnce,
    /// `rule.everyMinutes`.
    RuleEveryMinutes,
    /// `rule.everyHours`.
    RuleEveryHours,
    /// `rule.daily`.
    RuleDaily,
    /// `rule.weekdays`.
    RuleWeekdays,
    /// `rule.weekly`.
    RuleWeekly,
    /// `rule.zone.system`.
    RuleZoneSystem,
    /// `delete.action`.
    DeleteAction,
    /// `delete.title`.
    DeleteTitle,
    /// `delete.description`.
    DeleteDescription,
    /// `delete.confirm`.
    DeleteConfirm,
    /// `delete.cancel`.
    DeleteCancel,
    /// `delete.close`.
    DeleteClose,
    /// `delete.pending`.
    DeletePending,
    /// `list.more`.
    ListMore,
    /// `clear.action`.
    ClearAction,
    /// `clear.title`.
    ClearTitle,
    /// `clear.description`.
    ClearDescription,
    /// `clear.confirm`.
    ClearConfirm,
    /// `clear.pending`.
    ClearPending,
    /// `clear.close`.
    ClearClose,
    /// `toast.deleted`.
    ToastDeleted,
    /// `toast.deleteFailed`.
    ToastDeleteFailed,
    /// `toast.cleared.one`.
    ToastClearedOne,
    /// `toast.cleared.other`.
    ToastClearedOther,
    /// `toast.clearedNone`.
    ToastClearedNone,
    /// `toast.clearFailed`.
    ToastClearFailed,
    /// `card.open`.
    CardOpen,
    /// `card.openLabel`.
    CardOpenLabel,
    /// `card.deleted`.
    CardDeleted,
}

pub const KEY_COUNT: usize = 248;

impl TaskManagerKey {
    /// Every key in the English dictionary's insertion order.
    pub const ALL: [Self; KEY_COUNT] = [
        Self::HostCreate,
        Self::HostCreateMethod,
        Self::HostChatCreate,
        Self::HostCreatePrompt,
        Self::HostManualCreate,
        Self::HostCloseCreate,
        Self::HostCreating,
        Self::HostCreateError,
        Self::HostNotFuture,
        Self::HostInvalidRule,
        Self::HostTarget,
        Self::HostTargetNewOnce,
        Self::HostTargetNew,
        Self::HostLatestConversation,
        Self::HostCurrentConversation,
        Self::HostTargetNewOnceHelp,
        Self::HostTargetNewHelp,
        Self::HostProject,
        Self::HostDefaultProject,
        Self::HostUngrouped,
        Self::HostInterval,
        Self::HostMonthDay,
        Self::HostCustomRule,
        Self::HostNewSessionInterval,
        Self::HostLimitsLoading,
        Self::HostLimitsError,
        Self::HostPause,
        Self::HostResume,
        Self::HostRun,
        Self::HostRunAfterInterval,
        Self::HostSaveError,
        Self::HostConflict,
        Self::HostReapply,
        Self::HostRunError,
        Self::HostExecutionPending,
        Self::HostExecutionActive,
        Self::HostSessionAfterFirstRun,
        Self::StatusPaused,
        Self::StatusEnded,
        Self::HostOpenDeliverySession,
        Self::HostFrequencyMonthly,
        Self::HostFrequencyAdvanced,
        Self::Panel,
        Self::Title,
        Self::NewAction,
        Self::ListLabel,
        Self::ListNextPrefix,
        Self::ListLoading,
        Self::ListError,
        Self::ListRetry,
        Self::ListEmpty,
        Self::ListEmptyActive,
        Self::ListEmptyPaused,
        Self::ListEmptyInactive,
        Self::ListNoMatches,
        Self::SearchLabel,
        Self::SearchPlaceholder,
        Self::SearchClear,
        Self::EmptyAction,
        Self::StatusFilterLabel,
        Self::StatusFilterAll,
        Self::StatusActive,
        Self::DetailLabel,
        Self::DetailClose,
        Self::DetailMore,
        Self::DetailNextRun,
        Self::DetailTabs,
        Self::DetailRule,
        Self::DetailRecords,
        Self::DeliveryEmpty,
        Self::DeliveryLoading,
        Self::DeliveryError,
        Self::DeliveryNotFound,
        Self::DeliveryCursorError,
        Self::DeliveryRetry,
        Self::DeliveryRefresh,
        Self::DeliveryLoadMore,
        Self::DeliveryExpand,
        Self::DeliveryCollapse,
        Self::DeliveryPruned,
        Self::DeliveryRetention,
        Self::DeliveryRetentionBounds,
        Self::DeliveryRetentionExplanation,
        Self::DetailName,
        Self::DetailNamePlaceholder,
        Self::DetailInstruction,
        Self::DetailInstructionPlaceholder,
        Self::DetailSession,
        Self::DetailOpenSession,
        Self::DetailOpenSessionTitle,
        Self::DetailSessionLoading,
        Self::DetailSessionArchived,
        Self::DetailSessionUnavailable,
        Self::DetailMissing,
        Self::DeliveryLabel,
        Self::FrequencyOnce,
        Self::FrequencyEvery,
        Self::FrequencyHostMonthly,
        Self::FrequencyHostDailyInterval,
        Self::FrequencyHostWeeklyInterval,
        Self::FrequencyHostMonthlyInterval,
        Self::FrequencyHostZone,
        Self::FrequencyHostCustom,
        Self::TimeLocale,
        Self::TimeUtcPrefix,
        Self::FrequencyDaily,
        Self::FrequencyDailyLocal,
        Self::FrequencyWeekly,
        Self::FrequencyWeeklyLocal,
        Self::FrequencyCron,
        Self::FrequencyCronLocal,
        Self::FrequencyCronRule,
        Self::CronListJoin,
        Self::CronPartJoin,
        Self::CronWeekdayName,
        Self::CronWeekdayRange,
        Self::CronMonths,
        Self::CronDayEvery,
        Self::CronDayWeekdays,
        Self::CronDayMonthDays,
        Self::CronDayBoth,
        Self::CronDayBothStarred,
        Self::CronHoursRange,
        Self::CronHoursList,
        Self::CronTimeEveryMinute,
        Self::CronTimeEveryMinutes,
        Self::CronTimeJoinedEveryMinute,
        Self::CronTimeJoinedEveryMinutes,
        Self::CronTimeEveryHour,
        Self::CronTimeJoinedEveryHour,
        Self::CronTimeEveryNHours,
        Self::CronTimeJoinedEveryNHours,
        Self::CronTimeHourlyAt,
        Self::CronTimeJoinedHourlyAt,
        Self::CronTimeHoursEveryMinute,
        Self::CronTimeHoursEveryMinutes,
        Self::CronTimeAt,
        Self::CronTimeHoursAt,
        Self::FrequencyWeekdayJoin,
        Self::FrequencyWeekday1,
        Self::FrequencyWeekday2,
        Self::FrequencyWeekday3,
        Self::FrequencyWeekday4,
        Self::FrequencyWeekday5,
        Self::FrequencyWeekday6,
        Self::FrequencyWeekday7,
        Self::UnitDayOne,
        Self::UnitDayOther,
        Self::UnitHourOne,
        Self::UnitHourOther,
        Self::UnitMinuteOne,
        Self::UnitMinuteOther,
        Self::UnitSecondOne,
        Self::UnitSecondOther,
        Self::RelativeNow,
        Self::RelativeFuture,
        Self::RelativeOverdue,
        Self::RecommendHeading,
        Self::RecommendDailyBriefTitle,
        Self::RecommendDailyBriefDescription,
        Self::RecommendDailyBriefSchedule,
        Self::RecommendDailyBriefPrompt,
        Self::RecommendWeeklyReviewTitle,
        Self::RecommendWeeklyReviewDescription,
        Self::RecommendWeeklyReviewSchedule,
        Self::RecommendWeeklyReviewPrompt,
        Self::RecommendIssueScanTitle,
        Self::RecommendIssueScanDescription,
        Self::RecommendIssueScanSchedule,
        Self::RecommendIssueScanPrompt,
        Self::RecommendPluginCompatTitle,
        Self::RecommendPluginCompatDescription,
        Self::RecommendPluginCompatSchedule,
        Self::RecommendPluginCompatPrompt,
        Self::RecommendTopicTrackingTitle,
        Self::RecommendTopicTrackingDescription,
        Self::RecommendTopicTrackingSchedule,
        Self::RecommendTopicTrackingPrompt,
        Self::RecommendBranchCleanupTitle,
        Self::RecommendBranchCleanupDescription,
        Self::RecommendBranchCleanupSchedule,
        Self::RecommendBranchCleanupPrompt,
        Self::RecommendWeatherTitle,
        Self::RecommendWeatherDescription,
        Self::RecommendWeatherSchedule,
        Self::RecommendWeatherPrompt,
        Self::RecommendWorkoutTitle,
        Self::RecommendWorkoutDescription,
        Self::RecommendWorkoutSchedule,
        Self::RecommendWorkoutPrompt,
        Self::TimingDate,
        Self::TimingTime,
        Self::TimingHour,
        Self::TimingMinute,
        Self::TimingSecond,
        Self::TimingPrevMonth,
        Self::TimingNextMonth,
        Self::TimingZone,
        Self::TimingZoneSearch,
        Self::TimingZoneNoResults,
        Self::TimingIntervalIncrease,
        Self::TimingIntervalDecrease,
        Self::RuleTitle,
        Self::RuleRepeat,
        Self::RuleWeekday,
        Self::RuleWeekdayOption,
        Self::RuleUnsaved,
        Self::RuleSave,
        Self::RuleSaving,
        Self::RuleInvalid,
        Self::RuleInvalidTitle,
        Self::RuleInvalidInterval,
        Self::RuleRequiredWeekday,
        Self::RuleInvalidMonthDay,
        Self::RuleInvalidTime,
        Self::RuleInvalidZone,
        Self::RuleTooComplex,
        Self::RuleCancel,
        Self::RuleOnce,
        Self::RuleEveryMinutes,
        Self::RuleEveryHours,
        Self::RuleDaily,
        Self::RuleWeekdays,
        Self::RuleWeekly,
        Self::RuleZoneSystem,
        Self::DeleteAction,
        Self::DeleteTitle,
        Self::DeleteDescription,
        Self::DeleteConfirm,
        Self::DeleteCancel,
        Self::DeleteClose,
        Self::DeletePending,
        Self::ListMore,
        Self::ClearAction,
        Self::ClearTitle,
        Self::ClearDescription,
        Self::ClearConfirm,
        Self::ClearPending,
        Self::ClearClose,
        Self::ToastDeleted,
        Self::ToastDeleteFailed,
        Self::ToastClearedOne,
        Self::ToastClearedOther,
        Self::ToastClearedNone,
        Self::ToastClearFailed,
        Self::CardOpen,
        Self::CardOpenLabel,
        Self::CardDeleted,
    ];

    /// The TypeScript spelling of this key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostCreate => "host.create",
            Self::HostCreateMethod => "host.createMethod",
            Self::HostChatCreate => "host.chatCreate",
            Self::HostCreatePrompt => "host.createPrompt",
            Self::HostManualCreate => "host.manualCreate",
            Self::HostCloseCreate => "host.closeCreate",
            Self::HostCreating => "host.creating",
            Self::HostCreateError => "host.createError",
            Self::HostNotFuture => "host.notFuture",
            Self::HostInvalidRule => "host.invalidRule",
            Self::HostTarget => "host.target",
            Self::HostTargetNewOnce => "host.targetNewOnce",
            Self::HostTargetNew => "host.targetNew",
            Self::HostLatestConversation => "host.latestConversation",
            Self::HostCurrentConversation => "host.currentConversation",
            Self::HostTargetNewOnceHelp => "host.targetNewOnceHelp",
            Self::HostTargetNewHelp => "host.targetNewHelp",
            Self::HostProject => "host.project",
            Self::HostDefaultProject => "host.defaultProject",
            Self::HostUngrouped => "host.ungrouped",
            Self::HostInterval => "host.interval",
            Self::HostMonthDay => "host.monthDay",
            Self::HostCustomRule => "host.customRule",
            Self::HostNewSessionInterval => "host.newSessionInterval",
            Self::HostLimitsLoading => "host.limitsLoading",
            Self::HostLimitsError => "host.limitsError",
            Self::HostPause => "host.pause",
            Self::HostResume => "host.resume",
            Self::HostRun => "host.run",
            Self::HostRunAfterInterval => "host.runAfterInterval",
            Self::HostSaveError => "host.saveError",
            Self::HostConflict => "host.conflict",
            Self::HostReapply => "host.reapply",
            Self::HostRunError => "host.runError",
            Self::HostExecutionPending => "host.executionPending",
            Self::HostExecutionActive => "host.executionActive",
            Self::HostSessionAfterFirstRun => "host.sessionAfterFirstRun",
            Self::StatusPaused => "status.paused",
            Self::StatusEnded => "status.ended",
            Self::HostOpenDeliverySession => "host.openDeliverySession",
            Self::HostFrequencyMonthly => "host.frequency.monthly",
            Self::HostFrequencyAdvanced => "host.frequency.advanced",
            Self::Panel => "panel",
            Self::Title => "title",
            Self::NewAction => "new.action",
            Self::ListLabel => "list.label",
            Self::ListNextPrefix => "list.nextPrefix",
            Self::ListLoading => "list.loading",
            Self::ListError => "list.error",
            Self::ListRetry => "list.retry",
            Self::ListEmpty => "list.empty",
            Self::ListEmptyActive => "list.emptyActive",
            Self::ListEmptyPaused => "list.emptyPaused",
            Self::ListEmptyInactive => "list.emptyInactive",
            Self::ListNoMatches => "list.noMatches",
            Self::SearchLabel => "search.label",
            Self::SearchPlaceholder => "search.placeholder",
            Self::SearchClear => "search.clear",
            Self::EmptyAction => "empty.action",
            Self::StatusFilterLabel => "statusFilter.label",
            Self::StatusFilterAll => "statusFilter.all",
            Self::StatusActive => "status.active",
            Self::DetailLabel => "detail.label",
            Self::DetailClose => "detail.close",
            Self::DetailMore => "detail.more",
            Self::DetailNextRun => "detail.nextRun",
            Self::DetailTabs => "detail.tabs",
            Self::DetailRule => "detail.rule",
            Self::DetailRecords => "detail.records",
            Self::DeliveryEmpty => "delivery.empty",
            Self::DeliveryLoading => "delivery.loading",
            Self::DeliveryError => "delivery.error",
            Self::DeliveryNotFound => "delivery.notFound",
            Self::DeliveryCursorError => "delivery.cursorError",
            Self::DeliveryRetry => "delivery.retry",
            Self::DeliveryRefresh => "delivery.refresh",
            Self::DeliveryLoadMore => "delivery.loadMore",
            Self::DeliveryExpand => "delivery.expand",
            Self::DeliveryCollapse => "delivery.collapse",
            Self::DeliveryPruned => "delivery.pruned",
            Self::DeliveryRetention => "delivery.retention",
            Self::DeliveryRetentionBounds => "delivery.retentionBounds",
            Self::DeliveryRetentionExplanation => "delivery.retentionExplanation",
            Self::DetailName => "detail.name",
            Self::DetailNamePlaceholder => "detail.namePlaceholder",
            Self::DetailInstruction => "detail.instruction",
            Self::DetailInstructionPlaceholder => "detail.instructionPlaceholder",
            Self::DetailSession => "detail.session",
            Self::DetailOpenSession => "detail.openSession",
            Self::DetailOpenSessionTitle => "detail.openSessionTitle",
            Self::DetailSessionLoading => "detail.sessionLoading",
            Self::DetailSessionArchived => "detail.sessionArchived",
            Self::DetailSessionUnavailable => "detail.sessionUnavailable",
            Self::DetailMissing => "detail.missing",
            Self::DeliveryLabel => "delivery.label",
            Self::FrequencyOnce => "frequency.once",
            Self::FrequencyEvery => "frequency.every",
            Self::FrequencyHostMonthly => "frequency.hostMonthly",
            Self::FrequencyHostDailyInterval => "frequency.hostDailyInterval",
            Self::FrequencyHostWeeklyInterval => "frequency.hostWeeklyInterval",
            Self::FrequencyHostMonthlyInterval => "frequency.hostMonthlyInterval",
            Self::FrequencyHostZone => "frequency.hostZone",
            Self::FrequencyHostCustom => "frequency.hostCustom",
            Self::TimeLocale => "time.locale",
            Self::TimeUtcPrefix => "time.utcPrefix",
            Self::FrequencyDaily => "frequency.daily",
            Self::FrequencyDailyLocal => "frequency.dailyLocal",
            Self::FrequencyWeekly => "frequency.weekly",
            Self::FrequencyWeeklyLocal => "frequency.weeklyLocal",
            Self::FrequencyCron => "frequency.cron",
            Self::FrequencyCronLocal => "frequency.cronLocal",
            Self::FrequencyCronRule => "frequency.cronRule",
            Self::CronListJoin => "cron.list.join",
            Self::CronPartJoin => "cron.part.join",
            Self::CronWeekdayName => "cron.weekday.name",
            Self::CronWeekdayRange => "cron.weekday.range",
            Self::CronMonths => "cron.months",
            Self::CronDayEvery => "cron.day.every",
            Self::CronDayWeekdays => "cron.day.weekdays",
            Self::CronDayMonthDays => "cron.day.monthDays",
            Self::CronDayBoth => "cron.day.both",
            Self::CronDayBothStarred => "cron.day.bothStarred",
            Self::CronHoursRange => "cron.hours.range",
            Self::CronHoursList => "cron.hours.list",
            Self::CronTimeEveryMinute => "cron.time.everyMinute",
            Self::CronTimeEveryMinutes => "cron.time.everyMinutes",
            Self::CronTimeJoinedEveryMinute => "cron.time.joinedEveryMinute",
            Self::CronTimeJoinedEveryMinutes => "cron.time.joinedEveryMinutes",
            Self::CronTimeEveryHour => "cron.time.everyHour",
            Self::CronTimeJoinedEveryHour => "cron.time.joinedEveryHour",
            Self::CronTimeEveryNHours => "cron.time.everyNHours",
            Self::CronTimeJoinedEveryNHours => "cron.time.joinedEveryNHours",
            Self::CronTimeHourlyAt => "cron.time.hourlyAt",
            Self::CronTimeJoinedHourlyAt => "cron.time.joinedHourlyAt",
            Self::CronTimeHoursEveryMinute => "cron.time.hoursEveryMinute",
            Self::CronTimeHoursEveryMinutes => "cron.time.hoursEveryMinutes",
            Self::CronTimeAt => "cron.time.at",
            Self::CronTimeHoursAt => "cron.time.hoursAt",
            Self::FrequencyWeekdayJoin => "frequency.weekday.join",
            Self::FrequencyWeekday1 => "frequency.weekday.1",
            Self::FrequencyWeekday2 => "frequency.weekday.2",
            Self::FrequencyWeekday3 => "frequency.weekday.3",
            Self::FrequencyWeekday4 => "frequency.weekday.4",
            Self::FrequencyWeekday5 => "frequency.weekday.5",
            Self::FrequencyWeekday6 => "frequency.weekday.6",
            Self::FrequencyWeekday7 => "frequency.weekday.7",
            Self::UnitDayOne => "unit.day.one",
            Self::UnitDayOther => "unit.day.other",
            Self::UnitHourOne => "unit.hour.one",
            Self::UnitHourOther => "unit.hour.other",
            Self::UnitMinuteOne => "unit.minute.one",
            Self::UnitMinuteOther => "unit.minute.other",
            Self::UnitSecondOne => "unit.second.one",
            Self::UnitSecondOther => "unit.second.other",
            Self::RelativeNow => "relative.now",
            Self::RelativeFuture => "relative.future",
            Self::RelativeOverdue => "relative.overdue",
            Self::RecommendHeading => "recommend.heading",
            Self::RecommendDailyBriefTitle => "recommend.dailyBrief.title",
            Self::RecommendDailyBriefDescription => "recommend.dailyBrief.description",
            Self::RecommendDailyBriefSchedule => "recommend.dailyBrief.schedule",
            Self::RecommendDailyBriefPrompt => "recommend.dailyBrief.prompt",
            Self::RecommendWeeklyReviewTitle => "recommend.weeklyReview.title",
            Self::RecommendWeeklyReviewDescription => "recommend.weeklyReview.description",
            Self::RecommendWeeklyReviewSchedule => "recommend.weeklyReview.schedule",
            Self::RecommendWeeklyReviewPrompt => "recommend.weeklyReview.prompt",
            Self::RecommendIssueScanTitle => "recommend.issueScan.title",
            Self::RecommendIssueScanDescription => "recommend.issueScan.description",
            Self::RecommendIssueScanSchedule => "recommend.issueScan.schedule",
            Self::RecommendIssueScanPrompt => "recommend.issueScan.prompt",
            Self::RecommendPluginCompatTitle => "recommend.pluginCompat.title",
            Self::RecommendPluginCompatDescription => "recommend.pluginCompat.description",
            Self::RecommendPluginCompatSchedule => "recommend.pluginCompat.schedule",
            Self::RecommendPluginCompatPrompt => "recommend.pluginCompat.prompt",
            Self::RecommendTopicTrackingTitle => "recommend.topicTracking.title",
            Self::RecommendTopicTrackingDescription => "recommend.topicTracking.description",
            Self::RecommendTopicTrackingSchedule => "recommend.topicTracking.schedule",
            Self::RecommendTopicTrackingPrompt => "recommend.topicTracking.prompt",
            Self::RecommendBranchCleanupTitle => "recommend.branchCleanup.title",
            Self::RecommendBranchCleanupDescription => "recommend.branchCleanup.description",
            Self::RecommendBranchCleanupSchedule => "recommend.branchCleanup.schedule",
            Self::RecommendBranchCleanupPrompt => "recommend.branchCleanup.prompt",
            Self::RecommendWeatherTitle => "recommend.weather.title",
            Self::RecommendWeatherDescription => "recommend.weather.description",
            Self::RecommendWeatherSchedule => "recommend.weather.schedule",
            Self::RecommendWeatherPrompt => "recommend.weather.prompt",
            Self::RecommendWorkoutTitle => "recommend.workout.title",
            Self::RecommendWorkoutDescription => "recommend.workout.description",
            Self::RecommendWorkoutSchedule => "recommend.workout.schedule",
            Self::RecommendWorkoutPrompt => "recommend.workout.prompt",
            Self::TimingDate => "timing.date",
            Self::TimingTime => "timing.time",
            Self::TimingHour => "timing.hour",
            Self::TimingMinute => "timing.minute",
            Self::TimingSecond => "timing.second",
            Self::TimingPrevMonth => "timing.prevMonth",
            Self::TimingNextMonth => "timing.nextMonth",
            Self::TimingZone => "timing.zone",
            Self::TimingZoneSearch => "timing.zoneSearch",
            Self::TimingZoneNoResults => "timing.zoneNoResults",
            Self::TimingIntervalIncrease => "timing.intervalIncrease",
            Self::TimingIntervalDecrease => "timing.intervalDecrease",
            Self::RuleTitle => "rule.title",
            Self::RuleRepeat => "rule.repeat",
            Self::RuleWeekday => "rule.weekday",
            Self::RuleWeekdayOption => "rule.weekdayOption",
            Self::RuleUnsaved => "rule.unsaved",
            Self::RuleSave => "rule.save",
            Self::RuleSaving => "rule.saving",
            Self::RuleInvalid => "rule.invalid",
            Self::RuleInvalidTitle => "rule.invalidTitle",
            Self::RuleInvalidInterval => "rule.invalidInterval",
            Self::RuleRequiredWeekday => "rule.requiredWeekday",
            Self::RuleInvalidMonthDay => "rule.invalidMonthDay",
            Self::RuleInvalidTime => "rule.invalidTime",
            Self::RuleInvalidZone => "rule.invalidZone",
            Self::RuleTooComplex => "rule.tooComplex",
            Self::RuleCancel => "rule.cancel",
            Self::RuleOnce => "rule.once",
            Self::RuleEveryMinutes => "rule.everyMinutes",
            Self::RuleEveryHours => "rule.everyHours",
            Self::RuleDaily => "rule.daily",
            Self::RuleWeekdays => "rule.weekdays",
            Self::RuleWeekly => "rule.weekly",
            Self::RuleZoneSystem => "rule.zone.system",
            Self::DeleteAction => "delete.action",
            Self::DeleteTitle => "delete.title",
            Self::DeleteDescription => "delete.description",
            Self::DeleteConfirm => "delete.confirm",
            Self::DeleteCancel => "delete.cancel",
            Self::DeleteClose => "delete.close",
            Self::DeletePending => "delete.pending",
            Self::ListMore => "list.more",
            Self::ClearAction => "clear.action",
            Self::ClearTitle => "clear.title",
            Self::ClearDescription => "clear.description",
            Self::ClearConfirm => "clear.confirm",
            Self::ClearPending => "clear.pending",
            Self::ClearClose => "clear.close",
            Self::ToastDeleted => "toast.deleted",
            Self::ToastDeleteFailed => "toast.deleteFailed",
            Self::ToastClearedOne => "toast.cleared.one",
            Self::ToastClearedOther => "toast.cleared.other",
            Self::ToastClearedNone => "toast.clearedNone",
            Self::ToastClearFailed => "toast.clearFailed",
            Self::CardOpen => "card.open",
            Self::CardOpenLabel => "card.openLabel",
            Self::CardDeleted => "card.deleted",
        }
    }

    /// Parse the TypeScript spelling of a key.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == key)
    }
}
