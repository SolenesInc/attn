//! What the daemon does when it starts, recovers, and becomes the home or stops being it, in Go's order. Each step belongs to
//! one feature, which registers it or lists it as not converted.

use std::sync::Arc;

use attn_rt::CancelCtx;

use super::Daemon;

/// One step, named after the Go function that does it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    AdoptInlineSeedBodies,
    AgentKey,
    ApplyHeadlessContextWindowCap,
    ApplyHeadlessTasksMode,
    AwaitGitHubCli,
    BeginLoginEnv,
    BeginRun,
    BindSocket,
    ClaimLeftoverSaves,
    ConfigureAnalytics,
    ConfigureHomeDial,
    ConfigureNotebookSync,
    ConfigureOutposts,
    ConfigurePhoneAccess,
    CopyImagesOfAsksOpenedBeforeImagesTravelled,
    DropStaleCopy,
    DropStaleCopyBeforeStart,
    EndRunningAskCommandRuns,
    EndRunningModuleCommandRuns,
    EnsureChiefs,
    EnsureCrewCollections,
    EnsureGardenCollections,
    EnsurePluginSupervisor,
    FailRunOfOtherMachines,
    FenceHome,
    FinishRecovery,
    FollowLoginEnv,
    HomeDesktopsListingChanged,
    ImportCrewHomes,
    InitBrout,
    KeepConversations,
    KeepMissingAskFiles,
    ListHomeDesktops,
    ListenForEmptyDesktops,
    LoadTerminals,
    MonitorBranches,
    NoticeCommandsCutByRestart,
    PauseAttentionCheckpoints,
    PauseInbox,
    ReapModulePrograms,
    ReapStrandedLanguageServers,
    ReapStrandedPluginRuntimes,
    ReconcileOutpostCommandTerminals,
    ReconcileSeedFileObservations,
    ReconcileUpdateRun,
    RecordDaemonStart,
    RecoverAttachments,
    RecoverAutomations,
    RecoverChatHarnesses,
    RecoverHarnessMonitors,
    RecoverInbox,
    RecoverInboxAfterRestart,
    RecoverInterruptedPluginSwaps,
    RecoverTerminals,
    RefreshDeclarativePlugins,
    RefreshGitHubHosts,
    RefreshJobQueueRole,
    ReloadBrout,
    RememberGitHubHosts,
    RememberPreviousRun,
    RemoveEmptyDesktops,
    RemoveLegacyStateFile,
    ResolveDueMonitors,
    ResumeHomeMove,
    ResumeLaunches,
    ResumePendingDelegations,
    ReviveRecoverableAgents,
    RunDesktopTileContent,
    RunSessionResolver,
    RunTileDocumentWatcher,
    SeedSessionLifecycles,
    ServeDiagnostics,
    ServeHttp,
    ServeSocket,
    SetTerminalHooks,
    SetUpModules,
    SettleAllRoutines,
    SettleAskTerminals,
    SettleEndedMove,
    SettleHiddenHomeDesktops,
    SettleJobQueueRole,
    SettleLeftoverSaves,
    SettleStartupMoveCheckTerminals,
    StartAttentionCheckpoints,
    StartBridgeSocket,
    StartEventBus,
    StartFileCache,
    StartHarnesses,
    StartJobQueue,
    StartPermanentMaintenance,
    StartReverseBridgeSocket,
    StartSessionMonitors,
    StopEmptyDesktopRemoval,
    StopModules,
    SweepOrphanSurfaceTiles,
    TileDocumentsHere,
    UpgradeStaleTerminals,
    ValidateSharedPtyHost,
    WatchEventBus,
    WatchRecoveredLaunches,
    WithdrawAnalytics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    /// Only while this daemon is the active home, and has been since the list began. The step's context ends when it stops
    /// being that; every other step's ends with the daemon.
    AtHome,
    /// Only on a home, also while it is held.
    OnHomeMachine,
    /// Not while the home is held or waits.
    NotIdle,
}

type Order = &'static [(Step, When)];

use Step::*;
use When::*;

/// Runs before the daemon takes the home's role.
pub const BEFORE_HOME: Order = &[
    (BeginLoginEnv, Always),
    (InitBrout, Always),
    (ResumeHomeMove, Always),
];

pub const START: Order = &[
    (FenceHome, Always),
    (ListenForEmptyDesktops, Always),
    (ListHomeDesktops, AtHome),
    (SweepOrphanSurfaceTiles, AtHome),
    (RemoveLegacyStateFile, Always),
    (EnsurePluginSupervisor, Always),
    (LoadTerminals, Always),
    (StartEventBus, Always),
    (EnsureGardenCollections, AtHome),
    (AdoptInlineSeedBodies, AtHome),
    (AgentKey, Always),
    (DropStaleCopyBeforeStart, Always),
    (ApplyHeadlessContextWindowCap, Always),
    (ApplyHeadlessTasksMode, Always),
    (CopyImagesOfAsksOpenedBeforeImagesTravelled, AtHome),
    (RecoverAttachments, NotIdle),
    (StartFileCache, Always),
    (ReapStrandedPluginRuntimes, Always),
    (ReapModulePrograms, Always),
    (RecoverInterruptedPluginSwaps, Always),
    (RefreshDeclarativePlugins, Always),
    (FailRunOfOtherMachines, NotIdle),
    (StartBridgeSocket, Always),
    (StartReverseBridgeSocket, Always),
    (ConfigureHomeDial, Always),
    (ConfigureOutposts, OnHomeMachine),
    (BeginRun, Always),
    (ConfigureAnalytics, Always),
    (ConfigurePhoneAccess, Always),
    (RecordDaemonStart, Always),
    (EnsureCrewCollections, AtHome),
    (ImportCrewHomes, AtHome),
    (EnsureChiefs, AtHome),
    (SettleHiddenHomeDesktops, AtHome),
    (RemoveEmptyDesktops, AtHome),
    (RememberPreviousRun, Always),
    (NoticeCommandsCutByRestart, NotIdle),
    (BindSocket, Always),
    (DropStaleCopy, Always),
    (SeedSessionLifecycles, Always),
    (StartSessionMonitors, Always),
    (ReapStrandedLanguageServers, Always),
    (FollowLoginEnv, Always),
    (RunDesktopTileContent, Always),
    (RunTileDocumentWatcher, Always),
    (TileDocumentsHere, Always),
    (SetUpModules, AtHome),
    (SetTerminalHooks, Always),
    (ServeHttp, Always),
    (ServeDiagnostics, Always),
    (RefreshGitHubHosts, Always),
    (MonitorBranches, Always),
    (StartHarnesses, Always),
    (StartJobQueue, Always),
    (WatchRecoveredLaunches, Always),
    (ClaimLeftoverSaves, Always),
    (ServeSocket, Always),
];

/// Runs beside the start once it is over. A step that fails ends it, and the daemon then goes on refusing what recovery
/// refuses.
pub const RECOVER: Order = &[
    (SettleLeftoverSaves, Always),
    (RecoverTerminals, Always),
    (SettleAskTerminals, Always),
    (EndRunningAskCommandRuns, AtHome),
    (EndRunningModuleCommandRuns, AtHome),
    (SettleStartupMoveCheckTerminals, Always),
    (RecoverHarnessMonitors, Always),
    (ReconcileOutpostCommandTerminals, Always),
    (ResumeLaunches, AtHome),
    (UpgradeStaleTerminals, Always),
    (ResolveDueMonitors, Always),
    (RunSessionResolver, Always),
    (ValidateSharedPtyHost, Always),
    (RecoverInboxAfterRestart, AtHome),
    (AwaitGitHubCli, Always),
    (RecoverAutomations, AtHome),
    (FinishRecovery, Always),
    (StartPermanentMaintenance, Always),
    (SettleAllRoutines, AtHome),
    (KeepMissingAskFiles, AtHome),
    (ReconcileUpdateRun, NotIdle),
];

/// The end of the recovery that no other activation of the home may run beside.
pub const RECOVER_HOME: Order = &[
    (ResumePendingDelegations, AtHome),
    (ReviveRecoverableAgents, AtHome),
    (StartAttentionCheckpoints, AtHome),
];

pub const AFTER_RECOVERY: Order = &[(SettleEndedMove, Always)];

/// Runs beside the recovery.
pub const AFTER_START: Order = &[
    (ReconcileSeedFileObservations, AtHome),
    (WatchEventBus, Always),
];

pub const PREPARE_HOME: Order = &[
    (HomeDesktopsListingChanged, AtHome),
    (EnsureGardenCollections, AtHome),
    (EnsureCrewCollections, AtHome),
    (ImportCrewHomes, AtHome),
    (EnsureChiefs, AtHome),
    (RemoveEmptyDesktops, AtHome),
];

pub const ACTIVATE_HOME: Order = &[
    (SetUpModules, AtHome),
    (RecoverChatHarnesses, AtHome),
    (SettleAskTerminals, AtHome),
    (SettleStartupMoveCheckTerminals, AtHome),
    (ResumeLaunches, AtHome),
    (ResumePendingDelegations, AtHome),
    (RecoverAutomations, AtHome),
    (SettleAllRoutines, AtHome),
    (KeepMissingAskFiles, AtHome),
    (RecoverInbox, AtHome),
    (ReviveRecoverableAgents, AtHome),
    (StartAttentionCheckpoints, AtHome),
];

pub const HOLD_HOME: Order = &[
    (WithdrawAnalytics, Always),
    (ConfigurePhoneAccess, Always),
    (ReloadBrout, Always),
    (ConfigureNotebookSync, Always),
    (StopModules, Always),
    (PauseInbox, Always),
    (PauseAttentionCheckpoints, Always),
    (StopEmptyDesktopRemoval, Always),
    (SettleJobQueueRole, Always),
    (KeepConversations, Always),
    (FenceHome, Always),
];

pub const RECONCILE_HOME: Order = &[
    (RememberGitHubHosts, AtHome),
    (ConfigureOutposts, Always),
    (ConfigureAnalytics, Always),
    (ConfigurePhoneAccess, Always),
    (ReloadBrout, Always),
    (RefreshJobQueueRole, Always),
    (ConfigureNotebookSync, Always),
];

pub const LEAVE_HOME: Order = &[
    (WithdrawAnalytics, Always),
    (StopModules, Always),
    (PauseInbox, Always),
    (PauseAttentionCheckpoints, Always),
    (StopEmptyDesktopRemoval, Always),
];

#[cfg(test)]
const ORDERS: &[Order] = &[
    BEFORE_HOME,
    START,
    RECOVER,
    RECOVER_HOME,
    AFTER_RECOVERY,
    AFTER_START,
    PREPARE_HOME,
    ACTIVATE_HOME,
    HOLD_HOME,
    RECONCILE_HOME,
    LEAVE_HOME,
];

/// The steps that every list names, to check that each has an owner.
#[cfg(test)]
pub fn all() -> impl Iterator<Item = Step> {
    ORDERS.iter().copied().flatten().map(|(step, _)| *step)
}

impl Daemon {
    /// Runs the steps in order and stops at the first that fails. `home` is the home's context from before the first step.
    pub async fn run_steps(
        self: &Arc<Self>,
        steps: Order,
        home: Option<&CancelCtx>,
    ) -> Result<(), String> {
        self.run_steps_but(steps, home, &[]).await
    }

    pub async fn run_steps_but(
        self: &Arc<Self>,
        steps: Order,
        home: Option<&CancelCtx>,
        left_alone: &[Step],
    ) -> Result<(), String> {
        for (step, when) in steps {
            if left_alone.contains(step) {
                continue;
            }
            let home = home.filter(|home| home.err().is_none());
            let due = match when {
                Always => true,
                AtHome => home.is_some(),
                OnHomeMachine => self.enrollment_status().is_home(),
                NotIdle => self.role.idle_reason().is_none(),
            };
            if due {
                let ctx = home.filter(|_| *when == AtHome);
                let ctx = ctx.unwrap_or(self.life.ctx()).clone();
                self.features.run_step(self, *step, ctx).await?;
            }
        }
        Ok(())
    }
}
