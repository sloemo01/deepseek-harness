// @generated from packages/client/ui-plugin-manager/src/client/locales.ts; do not edit by hand.
// Regenerate with the command documented in this unit's README.md.

/// Plugin manager locale key union (`PluginManagerLocaleKey`), in `zh` source-of-truth order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum PluginManagerLocaleKey {
    /// `panel`
    Panel,
    /// `settingsEntry`
    SettingsEntry,
    /// `clientSyncing`
    ClientSyncing,
    /// `clientSyncFailed`
    ClientSyncFailed,
    /// `clientSyncRetry`
    ClientSyncRetry,
    /// `title`
    Title,
    /// `intro`
    Intro,
    /// `infoLabel`
    InfoLabel,
    /// `infoDescription`
    InfoDescription,
    /// `loading`
    Loading,
    /// `error`
    Error,
    /// `unavailable`
    Unavailable,
    /// `retry`
    Retry,
    /// `refresh`
    Refresh,
    /// `refreshError`
    RefreshError,
    /// `empty`
    Empty,
    /// `addPlugin`
    AddPlugin,
    /// `chooseAddMethod`
    ChooseAddMethod,
    /// `installExisting`
    InstallExisting,
    /// `installExistingDescription`
    InstallExistingDescription,
    /// `restartNotice`
    RestartNotice,
    /// `restartReasonNoHmr`
    RestartReasonNoHmr,
    /// `restartReasonPackageMoved`
    RestartReasonPackageMoved,
    /// `restartReasonHostModule`
    RestartReasonHostModule,
    /// `restartReasonUnmanagedPlugin`
    RestartReasonUnmanagedPlugin,
    /// `restartReasonModuleComparison`
    RestartReasonModuleComparison,
    /// `overriddenNotice`
    OverriddenNotice,
    /// `bundlesTitle`
    BundlesTitle,
    /// `basicTitle`
    BasicTitle,
    /// `extensionsTitle`
    ExtensionsTitle,
    /// `moreTitle`
    MoreTitle,
    /// `moreAction`
    MoreAction,
    /// `tabsLabel`
    TabsLabel,
    /// `installedTab`
    InstalledTab,
    /// `statusProblem`
    StatusProblem,
    /// `statusNotRunning`
    StatusNotRunning,
    /// `statusBeta`
    StatusBeta,
    /// `reasonLabel`
    ReasonLabel,
    /// `metadataError`
    MetadataError,
    /// `versionTag`
    VersionTag,
    /// `partsLabel`
    PartsLabel,
    /// `sourceTitle`
    SourceTitle,
    /// `sourceSpec`
    SourceSpec,
    /// `sourceBuiltIn`
    SourceBuiltIn,
    /// `sourceVersion`
    SourceVersion,
    /// `partsEmpty`
    PartsEmpty,
    /// `partsCountTotal`
    PartsCountTotal,
    /// `partsCountRunning`
    PartsCountRunning,
    /// `partsCountOff`
    PartsCountOff,
    /// `partOff`
    PartOff,
    /// `partsCountFailed`
    PartsCountFailed,
    /// `partsFilter`
    PartsFilter,
    /// `partsFilterEmpty`
    PartsFilterEmpty,
    /// `partToggle`
    PartToggle,
    /// `rowPhasePending`
    RowPhasePending,
    /// `rowPhaseLoading`
    RowPhaseLoading,
    /// `rowPhaseActive`
    RowPhaseActive,
    /// `rowPhaseFailed`
    RowPhaseFailed,
    /// `rowPhaseUnloading`
    RowPhaseUnloading,
    /// `enableToggle`
    EnableToggle,
    /// `applyingChange`
    ApplyingChange,
    /// `openDetail`
    OpenDetail,
    /// `backToList`
    BackToList,
    /// `crumbRoot`
    CrumbRoot,
    /// `backToPackage`
    BackToPackage,
    /// `configureRow`
    ConfigureRow,
    /// `rowStateIdle`
    RowStateIdle,
    /// `uninstall`
    Uninstall,
    /// `uninstallLabel`
    UninstallLabel,
    /// `installTitle`
    InstallTitle,
    /// `installDescription`
    InstallDescription,
    /// `installSpecLabel`
    InstallSpecLabel,
    /// `installSpecPlaceholder`
    InstallSpecPlaceholder,
    /// `installGuideToggle`
    InstallGuideToggle,
    /// `installGuideHide`
    InstallGuideHide,
    /// `installGuideIdTitle`
    InstallGuideIdTitle,
    /// `installGuideIdExample`
    InstallGuideIdExample,
    /// `installGuideIdHint`
    InstallGuideIdHint,
    /// `installGuideExampleLabel`
    InstallGuideExampleLabel,
    /// `installGitTemplateHint`
    InstallGitTemplateHint,
    /// `installPathTemplateHint`
    InstallPathTemplateHint,
    /// `installGuideFill`
    InstallGuideFill,
    /// `installGuideFillAria`
    InstallGuideFillAria,
    /// `installGuideSafety`
    InstallGuideSafety,
    /// `installUpgradeNotice`
    InstallUpgradeNotice,
    /// `registryToggle`
    RegistryToggle,
    /// `registryLegend`
    RegistryLegend,
    /// `registryDefault`
    RegistryDefault,
    /// `registryOfficial`
    RegistryOfficial,
    /// `registryNpmmirror`
    RegistryNpmmirror,
    /// `registryCustom`
    RegistryCustom,
    /// `registryCustomPlaceholder`
    RegistryCustomPlaceholder,
    /// `registryCustomHint`
    RegistryCustomHint,
    /// `registryCustomInvalid`
    RegistryCustomInvalid,
    /// `registryListSeparator`
    RegistryListSeparator,
    /// `sentenceSeparator`
    SentenceSeparator,
    /// `installRun`
    InstallRun,
    /// `installChecking`
    InstallChecking,
    /// `installConfirmedTitle`
    InstallConfirmedTitle,
    /// `installConfirmedRefused`
    InstallConfirmedRefused,
    /// `installProblemInvalid`
    InstallProblemInvalid,
    /// `installProblemInstalled`
    InstallProblemInstalled,
    /// `installProblemShipped`
    InstallProblemShipped,
    /// `installBundledTitle`
    InstallBundledTitle,
    /// `installBundledDescription`
    InstallBundledDescription,
    /// `installProblemNotFound`
    InstallProblemNotFound,
    /// `installProblemNotPackage`
    InstallProblemNotPackage,
    /// `installProblemNotBundle`
    InstallProblemNotBundle,
    /// `installProblemNetwork`
    InstallProblemNetwork,
    /// `installProblemNetworkAll`
    InstallProblemNetworkAll,
    /// `installProblemUnknown`
    InstallProblemUnknown,
    /// `installingTitle`
    InstallingTitle,
    /// `installedTitle`
    InstalledTitle,
    /// `statusNotInstalled`
    StatusNotInstalled,
    /// `statusMissingFiles`
    StatusMissingFiles,
    /// `statusUpdateAvailable`
    StatusUpdateAvailable,
    /// `sourceNotInstalled`
    SourceNotInstalled,
    /// `sourceTargetSpec`
    SourceTargetSpec,
    /// `sourceTargetVersion`
    SourceTargetVersion,
    /// `update`
    Update,
    /// `updateLabel`
    UpdateLabel,
    /// `versionsTitle`
    VersionsTitle,
    /// `versionsRecheck`
    VersionsRecheck,
    /// `versionsChecking`
    VersionsChecking,
    /// `versionsAvailable`
    VersionsAvailable,
    /// `versionsPublished`
    VersionsPublished,
    /// `versionsLatest`
    VersionsLatest,
    /// `versionsCheckedAt`
    VersionsCheckedAt,
    /// `versionsBlocked`
    VersionsBlocked,
    /// `versionsBlockedDetail`
    VersionsBlockedDetail,
    /// `versionsNoneInstallable`
    VersionsNoneInstallable,
    /// `versionsNoneInstallableDetail`
    VersionsNoneInstallableDetail,
    /// `versionsFailedNetwork`
    VersionsFailedNetwork,
    /// `versionsFailedOther`
    VersionsFailedOther,
    /// `versionsDetails`
    VersionsDetails,
    /// `versionsNewerCount`
    VersionsNewerCount,
    /// `versionsCollapse`
    VersionsCollapse,
    /// `versionsInstalledTag`
    VersionsInstalledTag,
    /// `versionsPrereleaseTag`
    VersionsPrereleaseTag,
    /// `versionsDeprecatedTag`
    VersionsDeprecatedTag,
    /// `versionsNeedsDsh`
    VersionsNeedsDsh,
    /// `versionsNotBundle`
    VersionsNotBundle,
    /// `versionsUpdateLabel`
    VersionsUpdateLabel,
    /// `versionsRegistry`
    VersionsRegistry,
    /// `versionsCheckedAtLabel`
    VersionsCheckedAtLabel,
    /// `versionsFallbackTag`
    VersionsFallbackTag,
    /// `versionsFallbackHint`
    VersionsFallbackHint,
    /// `versionsPrimaryTag`
    VersionsPrimaryTag,
    /// `versionsShowPrerelease`
    VersionsShowPrerelease,
    /// `versionsOmitted`
    VersionsOmitted,
    /// `versionsProblemNetwork`
    VersionsProblemNetwork,
    /// `versionsProblemNotFound`
    VersionsProblemNotFound,
    /// `versionsProblemUnknown`
    VersionsProblemUnknown,
    /// `updatesAvailable`
    UpdatesAvailable,
    /// `updatesNone`
    UpdatesNone,
    /// `updatesFailed`
    UpdatesFailed,
    /// `updateTitle`
    UpdateTitle,
    /// `updateSource`
    UpdateSource,
    /// `updateDescription`
    UpdateDescription,
    /// `updateRunning`
    UpdateRunning,
    /// `updateStepChecking`
    UpdateStepChecking,
    /// `updateStepRemoving`
    UpdateStepRemoving,
    /// `updateStepInstalling`
    UpdateStepInstalling,
    /// `updateStepRestoring`
    UpdateStepRestoring,
    /// `updateDone`
    UpdateDone,
    /// `updateDoneDetail`
    UpdateDoneDetail,
    /// `updateRestart`
    UpdateRestart,
    /// `updateRefused`
    UpdateRefused,
    /// `updateRemoveFailed`
    UpdateRemoveFailed,
    /// `updateRestored`
    UpdateRestored,
    /// `updateRestoredDetail`
    UpdateRestoredDetail,
    /// `updateKept`
    UpdateKept,
    /// `updateKeptDetail`
    UpdateKeptDetail,
    /// `updateBroken`
    UpdateBroken,
    /// `updateBrokenDetail`
    UpdateBrokenDetail,
    /// `updateLost`
    UpdateLost,
    /// `updateLostDetail`
    UpdateLostDetail,
    /// `updateOutput`
    UpdateOutput,
    /// `updateFinish`
    UpdateFinish,
    /// `installFailedTitle`
    InstallFailedTitle,
    /// `installGithubFailedTitle`
    InstallGithubFailedTitle,
    /// `installGithubTimeoutTitle`
    InstallGithubTimeoutTitle,
    /// `installGithubFailedDescription`
    InstallGithubFailedDescription,
    /// `installUseGithubMirror`
    InstallUseGithubMirror,
    /// `installTryAnotherWay`
    InstallTryAnotherWay,
    /// `installPackageLabel`
    InstallPackageLabel,
    /// `installEdit`
    InstallEdit,
    /// `installEditAria`
    InstallEditAria,
    /// `installCancelAndEdit`
    InstallCancelAndEdit,
    /// `installApplyingCancellationError`
    InstallApplyingCancellationError,
    /// `installReconcile`
    InstallReconcile,
    /// `installUnknownTitle`
    InstallUnknownTitle,
    /// `installUnknownDescription`
    InstallUnknownDescription,
    /// `installResultUnconfirmed`
    InstallResultUnconfirmed,
    /// `installAwaitingAcceptance`
    InstallAwaitingAcceptance,
    /// `installBackgroundUnknown`
    InstallBackgroundUnknown,
    /// `installCancel`
    InstallCancel,
    /// `installCloseCancels`
    InstallCloseCancels,
    /// `installViewTask`
    InstallViewTask,
    /// `installUnconfirmedTitle`
    InstallUnconfirmedTitle,
    /// `installBackgroundDone`
    InstallBackgroundDone,
    /// `installBackgroundFailed`
    InstallBackgroundFailed,
    /// `installBackgroundUnconfirmed`
    InstallBackgroundUnconfirmed,
    /// `installBackgroundApplying`
    InstallBackgroundApplying,
    /// `installStarting`
    InstallStarting,
    /// `installCancelling`
    InstallCancelling,
    /// `installApplying`
    InstallApplying,
    /// `installCancelledShort`
    InstallCancelledShort,
    /// `installCancelled`
    InstallCancelled,
    /// `installCancelUnconfirmed`
    InstallCancelUnconfirmed,
    /// `installEnableNow`
    InstallEnableNow,
    /// `installDetailsShow`
    InstallDetailsShow,
    /// `installDetailsHide`
    InstallDetailsHide,
    /// `installDetailsNoOutput`
    InstallDetailsNoOutput,
    /// `installVersion`
    InstallVersion,
    /// `installSubjectPath`
    InstallSubjectPath,
    /// `installSubjectGit`
    InstallSubjectGit,
    /// `installSubjectTarball`
    InstallSubjectTarball,
    /// `installLocation`
    InstallLocation,
    /// `installLogPath`
    InstallLogPath,
    /// `installRetry`
    InstallRetry,
    /// `installChangeRegistry`
    InstallChangeRegistry,
    /// `installAttempt`
    InstallAttempt,
    /// `installAttemptBadge`
    InstallAttemptBadge,
    /// `installFailureNetwork`
    InstallFailureNetwork,
    /// `installFailureNetworkAll`
    InstallFailureNetworkAll,
    /// `installFailureNetworkHost`
    InstallFailureNetworkHost,
    /// `installFailureNotFound`
    InstallFailureNotFound,
    /// `installFailureNoMatchingVersion`
    InstallFailureNoMatchingVersion,
    /// `installFailureDiskFull`
    InstallFailureDiskFull,
    /// `installFailurePermission`
    InstallFailurePermission,
    /// `installFailureBuildBlocked`
    InstallFailureBuildBlocked,
    /// `installFailureBuildBlockedManual`
    InstallFailureBuildBlockedManual,
    /// `installFailureIntegrity`
    InstallFailureIntegrity,
    /// `installFailureTimeout`
    InstallFailureTimeout,
    /// `installFailurePnpmMissing`
    InstallFailurePnpmMissing,
    /// `installFailureGeneric`
    InstallFailureGeneric,
    /// `installFailedEnabling`
    InstallFailedEnabling,
    /// `terminalCommandLine`
    TerminalCommandLine,
    /// `terminalRunning`
    TerminalRunning,
    /// `terminalFailed`
    TerminalFailed,
    /// `terminalDone`
    TerminalDone,
    /// `terminalCopy`
    TerminalCopy,
    /// `terminalCopied`
    TerminalCopied,
    /// `terminalNoOutput`
    TerminalNoOutput,
    /// `terminalCollapseAria`
    TerminalCollapseAria,
    /// `terminalCollapse`
    TerminalCollapse,
    /// `terminalExpandAria`
    TerminalExpandAria,
    /// `terminalExpand`
    TerminalExpand,
    /// `terminalExitCode`
    TerminalExitCode,
    /// `terminalSignal`
    TerminalSignal,
    /// `terminalNoExitCode`
    TerminalNoExitCode,
    /// `installDoneNothing`
    InstallDoneNothing,
    /// `installDoneRestart`
    InstallDoneRestart,
    /// `installDoneApproved`
    InstallDoneApproved,
    /// `installDoneOtherVersion`
    InstallDoneOtherVersion,
    /// `installApprovalTitle`
    InstallApprovalTitle,
    /// `installApprovalDescription`
    InstallApprovalDescription,
    /// `installApprovalConsequence`
    InstallApprovalConsequence,
    /// `installApprovalCaution`
    InstallApprovalCaution,
    /// `installApproveAndRetry`
    InstallApproveAndRetry,
    /// `installClose`
    InstallClose,
    /// `close`
    Close,
    /// `cancel`
    Cancel,
    /// `confirmUninstallTitle`
    ConfirmUninstallTitle,
    /// `confirmUninstallDescription`
    ConfirmUninstallDescription,
    /// `confirmUninstall`
    ConfirmUninstall,
    /// `failedEnable`
    FailedEnable,
    /// `failedDisable`
    FailedDisable,
    /// `failedUninstall`
    FailedUninstall,
    /// `failedRowEnable`
    FailedRowEnable,
    /// `failedRowDisable`
    FailedRowDisable,
    /// `reasonManagementRequired`
    ReasonManagementRequired,
    /// `reasonUnaddressable`
    ReasonUnaddressable,
    /// `reasonUnknownPlugin`
    ReasonUnknownPlugin,
    /// `reasonInvalidSpec`
    ReasonInvalidSpec,
    /// `reasonAlreadyInstalled`
    ReasonAlreadyInstalled,
    /// `reasonAmbiguousInstall`
    ReasonAmbiguousInstall,
    /// `reasonNotBundle`
    ReasonNotBundle,
    /// `reasonNotRemovable`
    ReasonNotRemovable,
    /// `reasonStopProfile`
    ReasonStopProfile,
    /// `reasonBundleInUse`
    ReasonBundleInUse,
    /// `reasonStaleApproval`
    ReasonStaleApproval,
    /// `reasonIncompatibleVersion`
    ReasonIncompatibleVersion,
    /// `reasonIncompatibleVersionUnnamed`
    ReasonIncompatibleVersionUnnamed,
    /// `reasonUnsupportedPlatform`
    ReasonUnsupportedPlatform,
    /// `reasonIncompatibleInstall`
    ReasonIncompatibleInstall,
    /// `reasonIncompatibleInstalled`
    ReasonIncompatibleInstalled,
    /// `reasonUnexpectedPackage`
    ReasonUnexpectedPackage,
    /// `reasonOperationError`
    ReasonOperationError,
    /// `detailTitle`
    DetailTitle,
    /// `detailLoading`
    DetailLoading,
    /// `detailTooLarge`
    DetailTooLarge,
    /// `detailNetwork`
    DetailNetwork,
    /// `detailInvalid`
    DetailInvalid,
    /// `detailFailed`
    DetailFailed,
    /// `detailFootnotes`
    DetailFootnotes,
}

/// Number of keys in every dictionary.
pub const KEY_COUNT: usize = 297;

impl PluginManagerLocaleKey {
    /// Every key in source order.
    pub const ALL: [Self; KEY_COUNT] = [
        Self::Panel,
        Self::SettingsEntry,
        Self::ClientSyncing,
        Self::ClientSyncFailed,
        Self::ClientSyncRetry,
        Self::Title,
        Self::Intro,
        Self::InfoLabel,
        Self::InfoDescription,
        Self::Loading,
        Self::Error,
        Self::Unavailable,
        Self::Retry,
        Self::Refresh,
        Self::RefreshError,
        Self::Empty,
        Self::AddPlugin,
        Self::ChooseAddMethod,
        Self::InstallExisting,
        Self::InstallExistingDescription,
        Self::RestartNotice,
        Self::RestartReasonNoHmr,
        Self::RestartReasonPackageMoved,
        Self::RestartReasonHostModule,
        Self::RestartReasonUnmanagedPlugin,
        Self::RestartReasonModuleComparison,
        Self::OverriddenNotice,
        Self::BundlesTitle,
        Self::BasicTitle,
        Self::ExtensionsTitle,
        Self::MoreTitle,
        Self::MoreAction,
        Self::TabsLabel,
        Self::InstalledTab,
        Self::StatusProblem,
        Self::StatusNotRunning,
        Self::StatusBeta,
        Self::ReasonLabel,
        Self::MetadataError,
        Self::VersionTag,
        Self::PartsLabel,
        Self::SourceTitle,
        Self::SourceSpec,
        Self::SourceBuiltIn,
        Self::SourceVersion,
        Self::PartsEmpty,
        Self::PartsCountTotal,
        Self::PartsCountRunning,
        Self::PartsCountOff,
        Self::PartOff,
        Self::PartsCountFailed,
        Self::PartsFilter,
        Self::PartsFilterEmpty,
        Self::PartToggle,
        Self::RowPhasePending,
        Self::RowPhaseLoading,
        Self::RowPhaseActive,
        Self::RowPhaseFailed,
        Self::RowPhaseUnloading,
        Self::EnableToggle,
        Self::ApplyingChange,
        Self::OpenDetail,
        Self::BackToList,
        Self::CrumbRoot,
        Self::BackToPackage,
        Self::ConfigureRow,
        Self::RowStateIdle,
        Self::Uninstall,
        Self::UninstallLabel,
        Self::InstallTitle,
        Self::InstallDescription,
        Self::InstallSpecLabel,
        Self::InstallSpecPlaceholder,
        Self::InstallGuideToggle,
        Self::InstallGuideHide,
        Self::InstallGuideIdTitle,
        Self::InstallGuideIdExample,
        Self::InstallGuideIdHint,
        Self::InstallGuideExampleLabel,
        Self::InstallGitTemplateHint,
        Self::InstallPathTemplateHint,
        Self::InstallGuideFill,
        Self::InstallGuideFillAria,
        Self::InstallGuideSafety,
        Self::InstallUpgradeNotice,
        Self::RegistryToggle,
        Self::RegistryLegend,
        Self::RegistryDefault,
        Self::RegistryOfficial,
        Self::RegistryNpmmirror,
        Self::RegistryCustom,
        Self::RegistryCustomPlaceholder,
        Self::RegistryCustomHint,
        Self::RegistryCustomInvalid,
        Self::RegistryListSeparator,
        Self::SentenceSeparator,
        Self::InstallRun,
        Self::InstallChecking,
        Self::InstallConfirmedTitle,
        Self::InstallConfirmedRefused,
        Self::InstallProblemInvalid,
        Self::InstallProblemInstalled,
        Self::InstallProblemShipped,
        Self::InstallBundledTitle,
        Self::InstallBundledDescription,
        Self::InstallProblemNotFound,
        Self::InstallProblemNotPackage,
        Self::InstallProblemNotBundle,
        Self::InstallProblemNetwork,
        Self::InstallProblemNetworkAll,
        Self::InstallProblemUnknown,
        Self::InstallingTitle,
        Self::InstalledTitle,
        Self::StatusNotInstalled,
        Self::StatusMissingFiles,
        Self::StatusUpdateAvailable,
        Self::SourceNotInstalled,
        Self::SourceTargetSpec,
        Self::SourceTargetVersion,
        Self::Update,
        Self::UpdateLabel,
        Self::VersionsTitle,
        Self::VersionsRecheck,
        Self::VersionsChecking,
        Self::VersionsAvailable,
        Self::VersionsPublished,
        Self::VersionsLatest,
        Self::VersionsCheckedAt,
        Self::VersionsBlocked,
        Self::VersionsBlockedDetail,
        Self::VersionsNoneInstallable,
        Self::VersionsNoneInstallableDetail,
        Self::VersionsFailedNetwork,
        Self::VersionsFailedOther,
        Self::VersionsDetails,
        Self::VersionsNewerCount,
        Self::VersionsCollapse,
        Self::VersionsInstalledTag,
        Self::VersionsPrereleaseTag,
        Self::VersionsDeprecatedTag,
        Self::VersionsNeedsDsh,
        Self::VersionsNotBundle,
        Self::VersionsUpdateLabel,
        Self::VersionsRegistry,
        Self::VersionsCheckedAtLabel,
        Self::VersionsFallbackTag,
        Self::VersionsFallbackHint,
        Self::VersionsPrimaryTag,
        Self::VersionsShowPrerelease,
        Self::VersionsOmitted,
        Self::VersionsProblemNetwork,
        Self::VersionsProblemNotFound,
        Self::VersionsProblemUnknown,
        Self::UpdatesAvailable,
        Self::UpdatesNone,
        Self::UpdatesFailed,
        Self::UpdateTitle,
        Self::UpdateSource,
        Self::UpdateDescription,
        Self::UpdateRunning,
        Self::UpdateStepChecking,
        Self::UpdateStepRemoving,
        Self::UpdateStepInstalling,
        Self::UpdateStepRestoring,
        Self::UpdateDone,
        Self::UpdateDoneDetail,
        Self::UpdateRestart,
        Self::UpdateRefused,
        Self::UpdateRemoveFailed,
        Self::UpdateRestored,
        Self::UpdateRestoredDetail,
        Self::UpdateKept,
        Self::UpdateKeptDetail,
        Self::UpdateBroken,
        Self::UpdateBrokenDetail,
        Self::UpdateLost,
        Self::UpdateLostDetail,
        Self::UpdateOutput,
        Self::UpdateFinish,
        Self::InstallFailedTitle,
        Self::InstallGithubFailedTitle,
        Self::InstallGithubTimeoutTitle,
        Self::InstallGithubFailedDescription,
        Self::InstallUseGithubMirror,
        Self::InstallTryAnotherWay,
        Self::InstallPackageLabel,
        Self::InstallEdit,
        Self::InstallEditAria,
        Self::InstallCancelAndEdit,
        Self::InstallApplyingCancellationError,
        Self::InstallReconcile,
        Self::InstallUnknownTitle,
        Self::InstallUnknownDescription,
        Self::InstallResultUnconfirmed,
        Self::InstallAwaitingAcceptance,
        Self::InstallBackgroundUnknown,
        Self::InstallCancel,
        Self::InstallCloseCancels,
        Self::InstallViewTask,
        Self::InstallUnconfirmedTitle,
        Self::InstallBackgroundDone,
        Self::InstallBackgroundFailed,
        Self::InstallBackgroundUnconfirmed,
        Self::InstallBackgroundApplying,
        Self::InstallStarting,
        Self::InstallCancelling,
        Self::InstallApplying,
        Self::InstallCancelledShort,
        Self::InstallCancelled,
        Self::InstallCancelUnconfirmed,
        Self::InstallEnableNow,
        Self::InstallDetailsShow,
        Self::InstallDetailsHide,
        Self::InstallDetailsNoOutput,
        Self::InstallVersion,
        Self::InstallSubjectPath,
        Self::InstallSubjectGit,
        Self::InstallSubjectTarball,
        Self::InstallLocation,
        Self::InstallLogPath,
        Self::InstallRetry,
        Self::InstallChangeRegistry,
        Self::InstallAttempt,
        Self::InstallAttemptBadge,
        Self::InstallFailureNetwork,
        Self::InstallFailureNetworkAll,
        Self::InstallFailureNetworkHost,
        Self::InstallFailureNotFound,
        Self::InstallFailureNoMatchingVersion,
        Self::InstallFailureDiskFull,
        Self::InstallFailurePermission,
        Self::InstallFailureBuildBlocked,
        Self::InstallFailureBuildBlockedManual,
        Self::InstallFailureIntegrity,
        Self::InstallFailureTimeout,
        Self::InstallFailurePnpmMissing,
        Self::InstallFailureGeneric,
        Self::InstallFailedEnabling,
        Self::TerminalCommandLine,
        Self::TerminalRunning,
        Self::TerminalFailed,
        Self::TerminalDone,
        Self::TerminalCopy,
        Self::TerminalCopied,
        Self::TerminalNoOutput,
        Self::TerminalCollapseAria,
        Self::TerminalCollapse,
        Self::TerminalExpandAria,
        Self::TerminalExpand,
        Self::TerminalExitCode,
        Self::TerminalSignal,
        Self::TerminalNoExitCode,
        Self::InstallDoneNothing,
        Self::InstallDoneRestart,
        Self::InstallDoneApproved,
        Self::InstallDoneOtherVersion,
        Self::InstallApprovalTitle,
        Self::InstallApprovalDescription,
        Self::InstallApprovalConsequence,
        Self::InstallApprovalCaution,
        Self::InstallApproveAndRetry,
        Self::InstallClose,
        Self::Close,
        Self::Cancel,
        Self::ConfirmUninstallTitle,
        Self::ConfirmUninstallDescription,
        Self::ConfirmUninstall,
        Self::FailedEnable,
        Self::FailedDisable,
        Self::FailedUninstall,
        Self::FailedRowEnable,
        Self::FailedRowDisable,
        Self::ReasonManagementRequired,
        Self::ReasonUnaddressable,
        Self::ReasonUnknownPlugin,
        Self::ReasonInvalidSpec,
        Self::ReasonAlreadyInstalled,
        Self::ReasonAmbiguousInstall,
        Self::ReasonNotBundle,
        Self::ReasonNotRemovable,
        Self::ReasonStopProfile,
        Self::ReasonBundleInUse,
        Self::ReasonStaleApproval,
        Self::ReasonIncompatibleVersion,
        Self::ReasonIncompatibleVersionUnnamed,
        Self::ReasonUnsupportedPlatform,
        Self::ReasonIncompatibleInstall,
        Self::ReasonIncompatibleInstalled,
        Self::ReasonUnexpectedPackage,
        Self::ReasonOperationError,
        Self::DetailTitle,
        Self::DetailLoading,
        Self::DetailTooLarge,
        Self::DetailNetwork,
        Self::DetailInvalid,
        Self::DetailFailed,
        Self::DetailFootnotes,
    ];

    /// The dictionary key exactly as the TypeScript client spells it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::SettingsEntry => "settingsEntry",
            Self::ClientSyncing => "clientSyncing",
            Self::ClientSyncFailed => "clientSyncFailed",
            Self::ClientSyncRetry => "clientSyncRetry",
            Self::Title => "title",
            Self::Intro => "intro",
            Self::InfoLabel => "infoLabel",
            Self::InfoDescription => "infoDescription",
            Self::Loading => "loading",
            Self::Error => "error",
            Self::Unavailable => "unavailable",
            Self::Retry => "retry",
            Self::Refresh => "refresh",
            Self::RefreshError => "refreshError",
            Self::Empty => "empty",
            Self::AddPlugin => "addPlugin",
            Self::ChooseAddMethod => "chooseAddMethod",
            Self::InstallExisting => "installExisting",
            Self::InstallExistingDescription => "installExistingDescription",
            Self::RestartNotice => "restartNotice",
            Self::RestartReasonNoHmr => "restartReasonNoHmr",
            Self::RestartReasonPackageMoved => "restartReasonPackageMoved",
            Self::RestartReasonHostModule => "restartReasonHostModule",
            Self::RestartReasonUnmanagedPlugin => "restartReasonUnmanagedPlugin",
            Self::RestartReasonModuleComparison => "restartReasonModuleComparison",
            Self::OverriddenNotice => "overriddenNotice",
            Self::BundlesTitle => "bundlesTitle",
            Self::BasicTitle => "basicTitle",
            Self::ExtensionsTitle => "extensionsTitle",
            Self::MoreTitle => "moreTitle",
            Self::MoreAction => "moreAction",
            Self::TabsLabel => "tabsLabel",
            Self::InstalledTab => "installedTab",
            Self::StatusProblem => "statusProblem",
            Self::StatusNotRunning => "statusNotRunning",
            Self::StatusBeta => "statusBeta",
            Self::ReasonLabel => "reasonLabel",
            Self::MetadataError => "metadataError",
            Self::VersionTag => "versionTag",
            Self::PartsLabel => "partsLabel",
            Self::SourceTitle => "sourceTitle",
            Self::SourceSpec => "sourceSpec",
            Self::SourceBuiltIn => "sourceBuiltIn",
            Self::SourceVersion => "sourceVersion",
            Self::PartsEmpty => "partsEmpty",
            Self::PartsCountTotal => "partsCountTotal",
            Self::PartsCountRunning => "partsCountRunning",
            Self::PartsCountOff => "partsCountOff",
            Self::PartOff => "partOff",
            Self::PartsCountFailed => "partsCountFailed",
            Self::PartsFilter => "partsFilter",
            Self::PartsFilterEmpty => "partsFilterEmpty",
            Self::PartToggle => "partToggle",
            Self::RowPhasePending => "rowPhasePending",
            Self::RowPhaseLoading => "rowPhaseLoading",
            Self::RowPhaseActive => "rowPhaseActive",
            Self::RowPhaseFailed => "rowPhaseFailed",
            Self::RowPhaseUnloading => "rowPhaseUnloading",
            Self::EnableToggle => "enableToggle",
            Self::ApplyingChange => "applyingChange",
            Self::OpenDetail => "openDetail",
            Self::BackToList => "backToList",
            Self::CrumbRoot => "crumbRoot",
            Self::BackToPackage => "backToPackage",
            Self::ConfigureRow => "configureRow",
            Self::RowStateIdle => "rowStateIdle",
            Self::Uninstall => "uninstall",
            Self::UninstallLabel => "uninstallLabel",
            Self::InstallTitle => "installTitle",
            Self::InstallDescription => "installDescription",
            Self::InstallSpecLabel => "installSpecLabel",
            Self::InstallSpecPlaceholder => "installSpecPlaceholder",
            Self::InstallGuideToggle => "installGuideToggle",
            Self::InstallGuideHide => "installGuideHide",
            Self::InstallGuideIdTitle => "installGuideIdTitle",
            Self::InstallGuideIdExample => "installGuideIdExample",
            Self::InstallGuideIdHint => "installGuideIdHint",
            Self::InstallGuideExampleLabel => "installGuideExampleLabel",
            Self::InstallGitTemplateHint => "installGitTemplateHint",
            Self::InstallPathTemplateHint => "installPathTemplateHint",
            Self::InstallGuideFill => "installGuideFill",
            Self::InstallGuideFillAria => "installGuideFillAria",
            Self::InstallGuideSafety => "installGuideSafety",
            Self::InstallUpgradeNotice => "installUpgradeNotice",
            Self::RegistryToggle => "registryToggle",
            Self::RegistryLegend => "registryLegend",
            Self::RegistryDefault => "registryDefault",
            Self::RegistryOfficial => "registryOfficial",
            Self::RegistryNpmmirror => "registryNpmmirror",
            Self::RegistryCustom => "registryCustom",
            Self::RegistryCustomPlaceholder => "registryCustomPlaceholder",
            Self::RegistryCustomHint => "registryCustomHint",
            Self::RegistryCustomInvalid => "registryCustomInvalid",
            Self::RegistryListSeparator => "registryListSeparator",
            Self::SentenceSeparator => "sentenceSeparator",
            Self::InstallRun => "installRun",
            Self::InstallChecking => "installChecking",
            Self::InstallConfirmedTitle => "installConfirmedTitle",
            Self::InstallConfirmedRefused => "installConfirmedRefused",
            Self::InstallProblemInvalid => "installProblemInvalid",
            Self::InstallProblemInstalled => "installProblemInstalled",
            Self::InstallProblemShipped => "installProblemShipped",
            Self::InstallBundledTitle => "installBundledTitle",
            Self::InstallBundledDescription => "installBundledDescription",
            Self::InstallProblemNotFound => "installProblemNotFound",
            Self::InstallProblemNotPackage => "installProblemNotPackage",
            Self::InstallProblemNotBundle => "installProblemNotBundle",
            Self::InstallProblemNetwork => "installProblemNetwork",
            Self::InstallProblemNetworkAll => "installProblemNetworkAll",
            Self::InstallProblemUnknown => "installProblemUnknown",
            Self::InstallingTitle => "installingTitle",
            Self::InstalledTitle => "installedTitle",
            Self::StatusNotInstalled => "statusNotInstalled",
            Self::StatusMissingFiles => "statusMissingFiles",
            Self::StatusUpdateAvailable => "statusUpdateAvailable",
            Self::SourceNotInstalled => "sourceNotInstalled",
            Self::SourceTargetSpec => "sourceTargetSpec",
            Self::SourceTargetVersion => "sourceTargetVersion",
            Self::Update => "update",
            Self::UpdateLabel => "updateLabel",
            Self::VersionsTitle => "versionsTitle",
            Self::VersionsRecheck => "versionsRecheck",
            Self::VersionsChecking => "versionsChecking",
            Self::VersionsAvailable => "versionsAvailable",
            Self::VersionsPublished => "versionsPublished",
            Self::VersionsLatest => "versionsLatest",
            Self::VersionsCheckedAt => "versionsCheckedAt",
            Self::VersionsBlocked => "versionsBlocked",
            Self::VersionsBlockedDetail => "versionsBlockedDetail",
            Self::VersionsNoneInstallable => "versionsNoneInstallable",
            Self::VersionsNoneInstallableDetail => "versionsNoneInstallableDetail",
            Self::VersionsFailedNetwork => "versionsFailedNetwork",
            Self::VersionsFailedOther => "versionsFailedOther",
            Self::VersionsDetails => "versionsDetails",
            Self::VersionsNewerCount => "versionsNewerCount",
            Self::VersionsCollapse => "versionsCollapse",
            Self::VersionsInstalledTag => "versionsInstalledTag",
            Self::VersionsPrereleaseTag => "versionsPrereleaseTag",
            Self::VersionsDeprecatedTag => "versionsDeprecatedTag",
            Self::VersionsNeedsDsh => "versionsNeedsDsh",
            Self::VersionsNotBundle => "versionsNotBundle",
            Self::VersionsUpdateLabel => "versionsUpdateLabel",
            Self::VersionsRegistry => "versionsRegistry",
            Self::VersionsCheckedAtLabel => "versionsCheckedAtLabel",
            Self::VersionsFallbackTag => "versionsFallbackTag",
            Self::VersionsFallbackHint => "versionsFallbackHint",
            Self::VersionsPrimaryTag => "versionsPrimaryTag",
            Self::VersionsShowPrerelease => "versionsShowPrerelease",
            Self::VersionsOmitted => "versionsOmitted",
            Self::VersionsProblemNetwork => "versionsProblemNetwork",
            Self::VersionsProblemNotFound => "versionsProblemNotFound",
            Self::VersionsProblemUnknown => "versionsProblemUnknown",
            Self::UpdatesAvailable => "updatesAvailable",
            Self::UpdatesNone => "updatesNone",
            Self::UpdatesFailed => "updatesFailed",
            Self::UpdateTitle => "updateTitle",
            Self::UpdateSource => "updateSource",
            Self::UpdateDescription => "updateDescription",
            Self::UpdateRunning => "updateRunning",
            Self::UpdateStepChecking => "updateStepChecking",
            Self::UpdateStepRemoving => "updateStepRemoving",
            Self::UpdateStepInstalling => "updateStepInstalling",
            Self::UpdateStepRestoring => "updateStepRestoring",
            Self::UpdateDone => "updateDone",
            Self::UpdateDoneDetail => "updateDoneDetail",
            Self::UpdateRestart => "updateRestart",
            Self::UpdateRefused => "updateRefused",
            Self::UpdateRemoveFailed => "updateRemoveFailed",
            Self::UpdateRestored => "updateRestored",
            Self::UpdateRestoredDetail => "updateRestoredDetail",
            Self::UpdateKept => "updateKept",
            Self::UpdateKeptDetail => "updateKeptDetail",
            Self::UpdateBroken => "updateBroken",
            Self::UpdateBrokenDetail => "updateBrokenDetail",
            Self::UpdateLost => "updateLost",
            Self::UpdateLostDetail => "updateLostDetail",
            Self::UpdateOutput => "updateOutput",
            Self::UpdateFinish => "updateFinish",
            Self::InstallFailedTitle => "installFailedTitle",
            Self::InstallGithubFailedTitle => "installGithubFailedTitle",
            Self::InstallGithubTimeoutTitle => "installGithubTimeoutTitle",
            Self::InstallGithubFailedDescription => "installGithubFailedDescription",
            Self::InstallUseGithubMirror => "installUseGithubMirror",
            Self::InstallTryAnotherWay => "installTryAnotherWay",
            Self::InstallPackageLabel => "installPackageLabel",
            Self::InstallEdit => "installEdit",
            Self::InstallEditAria => "installEditAria",
            Self::InstallCancelAndEdit => "installCancelAndEdit",
            Self::InstallApplyingCancellationError => "installApplyingCancellationError",
            Self::InstallReconcile => "installReconcile",
            Self::InstallUnknownTitle => "installUnknownTitle",
            Self::InstallUnknownDescription => "installUnknownDescription",
            Self::InstallResultUnconfirmed => "installResultUnconfirmed",
            Self::InstallAwaitingAcceptance => "installAwaitingAcceptance",
            Self::InstallBackgroundUnknown => "installBackgroundUnknown",
            Self::InstallCancel => "installCancel",
            Self::InstallCloseCancels => "installCloseCancels",
            Self::InstallViewTask => "installViewTask",
            Self::InstallUnconfirmedTitle => "installUnconfirmedTitle",
            Self::InstallBackgroundDone => "installBackgroundDone",
            Self::InstallBackgroundFailed => "installBackgroundFailed",
            Self::InstallBackgroundUnconfirmed => "installBackgroundUnconfirmed",
            Self::InstallBackgroundApplying => "installBackgroundApplying",
            Self::InstallStarting => "installStarting",
            Self::InstallCancelling => "installCancelling",
            Self::InstallApplying => "installApplying",
            Self::InstallCancelledShort => "installCancelledShort",
            Self::InstallCancelled => "installCancelled",
            Self::InstallCancelUnconfirmed => "installCancelUnconfirmed",
            Self::InstallEnableNow => "installEnableNow",
            Self::InstallDetailsShow => "installDetailsShow",
            Self::InstallDetailsHide => "installDetailsHide",
            Self::InstallDetailsNoOutput => "installDetailsNoOutput",
            Self::InstallVersion => "installVersion",
            Self::InstallSubjectPath => "installSubjectPath",
            Self::InstallSubjectGit => "installSubjectGit",
            Self::InstallSubjectTarball => "installSubjectTarball",
            Self::InstallLocation => "installLocation",
            Self::InstallLogPath => "installLogPath",
            Self::InstallRetry => "installRetry",
            Self::InstallChangeRegistry => "installChangeRegistry",
            Self::InstallAttempt => "installAttempt",
            Self::InstallAttemptBadge => "installAttemptBadge",
            Self::InstallFailureNetwork => "installFailureNetwork",
            Self::InstallFailureNetworkAll => "installFailureNetworkAll",
            Self::InstallFailureNetworkHost => "installFailureNetworkHost",
            Self::InstallFailureNotFound => "installFailureNotFound",
            Self::InstallFailureNoMatchingVersion => "installFailureNoMatchingVersion",
            Self::InstallFailureDiskFull => "installFailureDiskFull",
            Self::InstallFailurePermission => "installFailurePermission",
            Self::InstallFailureBuildBlocked => "installFailureBuildBlocked",
            Self::InstallFailureBuildBlockedManual => "installFailureBuildBlockedManual",
            Self::InstallFailureIntegrity => "installFailureIntegrity",
            Self::InstallFailureTimeout => "installFailureTimeout",
            Self::InstallFailurePnpmMissing => "installFailurePnpmMissing",
            Self::InstallFailureGeneric => "installFailureGeneric",
            Self::InstallFailedEnabling => "installFailedEnabling",
            Self::TerminalCommandLine => "terminalCommandLine",
            Self::TerminalRunning => "terminalRunning",
            Self::TerminalFailed => "terminalFailed",
            Self::TerminalDone => "terminalDone",
            Self::TerminalCopy => "terminalCopy",
            Self::TerminalCopied => "terminalCopied",
            Self::TerminalNoOutput => "terminalNoOutput",
            Self::TerminalCollapseAria => "terminalCollapseAria",
            Self::TerminalCollapse => "terminalCollapse",
            Self::TerminalExpandAria => "terminalExpandAria",
            Self::TerminalExpand => "terminalExpand",
            Self::TerminalExitCode => "terminalExitCode",
            Self::TerminalSignal => "terminalSignal",
            Self::TerminalNoExitCode => "terminalNoExitCode",
            Self::InstallDoneNothing => "installDoneNothing",
            Self::InstallDoneRestart => "installDoneRestart",
            Self::InstallDoneApproved => "installDoneApproved",
            Self::InstallDoneOtherVersion => "installDoneOtherVersion",
            Self::InstallApprovalTitle => "installApprovalTitle",
            Self::InstallApprovalDescription => "installApprovalDescription",
            Self::InstallApprovalConsequence => "installApprovalConsequence",
            Self::InstallApprovalCaution => "installApprovalCaution",
            Self::InstallApproveAndRetry => "installApproveAndRetry",
            Self::InstallClose => "installClose",
            Self::Close => "close",
            Self::Cancel => "cancel",
            Self::ConfirmUninstallTitle => "confirmUninstallTitle",
            Self::ConfirmUninstallDescription => "confirmUninstallDescription",
            Self::ConfirmUninstall => "confirmUninstall",
            Self::FailedEnable => "failedEnable",
            Self::FailedDisable => "failedDisable",
            Self::FailedUninstall => "failedUninstall",
            Self::FailedRowEnable => "failedRowEnable",
            Self::FailedRowDisable => "failedRowDisable",
            Self::ReasonManagementRequired => "reasonManagementRequired",
            Self::ReasonUnaddressable => "reasonUnaddressable",
            Self::ReasonUnknownPlugin => "reasonUnknownPlugin",
            Self::ReasonInvalidSpec => "reasonInvalidSpec",
            Self::ReasonAlreadyInstalled => "reasonAlreadyInstalled",
            Self::ReasonAmbiguousInstall => "reasonAmbiguousInstall",
            Self::ReasonNotBundle => "reasonNotBundle",
            Self::ReasonNotRemovable => "reasonNotRemovable",
            Self::ReasonStopProfile => "reasonStopProfile",
            Self::ReasonBundleInUse => "reasonBundleInUse",
            Self::ReasonStaleApproval => "reasonStaleApproval",
            Self::ReasonIncompatibleVersion => "reasonIncompatibleVersion",
            Self::ReasonIncompatibleVersionUnnamed => "reasonIncompatibleVersionUnnamed",
            Self::ReasonUnsupportedPlatform => "reasonUnsupportedPlatform",
            Self::ReasonIncompatibleInstall => "reasonIncompatibleInstall",
            Self::ReasonIncompatibleInstalled => "reasonIncompatibleInstalled",
            Self::ReasonUnexpectedPackage => "reasonUnexpectedPackage",
            Self::ReasonOperationError => "reasonOperationError",
            Self::DetailTitle => "detailTitle",
            Self::DetailLoading => "detailLoading",
            Self::DetailTooLarge => "detailTooLarge",
            Self::DetailNetwork => "detailNetwork",
            Self::DetailInvalid => "detailInvalid",
            Self::DetailFailed => "detailFailed",
            Self::DetailFootnotes => "detailFootnotes",
        }
    }
}
