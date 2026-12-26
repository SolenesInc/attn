package pausepoint

import (
	"bufio"
	"fmt"
	"net"
	"os"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
)

const (
	EnvPoints = "ATTN_PAUSE_AT"
	EnvSocket = "ATTN_PAUSE_SOCK"
	Release   = "go"
	Failed    = "failed"
	Every     = "*"
)

const (
	AnalyticsForwarded        = "analytics-forwarded"
	AnalyticsForwardRead      = "analytics-forward-read"
	AnalyticsForwardImporting = "analytics-forward-importing"
	PtyStreamRead             = "pty-stream-read"
	PtyHostWatchAll           = "pty-host-watch-all"
	PtyHostPromoted           = "pty-host-promoted"
	PtyHostArtifactsCollected = "pty-host-artifacts-collected"
	PtyWaitBlock              = "pty-wait-block"
	BusAnnounce               = "bus-announce"
	SettingCommitted          = "setting-committed"
	GardenCommitAnnouncing    = "garden-commit-announcing"
	BusEventHandled           = "bus-event-handled"
	BusCursorAdvanced         = "bus-cursor-advanced"
	BusProducersReading       = "bus-producers-reading"
	DocumentQueryReading      = "document-query-reading"
	GardenSeedsReading        = "garden-seeds-reading"
	SeedRollbackRead          = "seed-rollback-read"
	SeedBodiesAdopting        = "seed-bodies-adopting"
	SeedWaitRead              = "seed-wait-read"
	SeedWaitSaving            = "seed-wait-saving"

	SavedCheckoutBegun        = "saved-checkout-begun"
	SavedCheckoutRecorded     = "saved-checkout-recorded"
	SavedCheckoutRemoved      = "saved-checkout-removed"
	SavedCheckoutRestoring    = "saved-checkout-restoring"
	SavedCheckoutRestored     = "saved-checkout-restored"
	SavedCheckoutReleased     = "saved-checkout-released"
	SavedCheckoutsSettled     = "saved-checkouts-settled"
	SavedCheckoutPuttingBack  = "saved-checkout-putting-back"
	WorktreeClaimAwaited      = "worktree-claim-awaited"
	WorktreeReturnAwaited     = "worktree-return-awaited"
	WorktreeReturnClaiming    = "worktree-return-claiming"
	WorktreeReturnStarting    = "worktree-return-starting"
	WorktreeReturnFinished    = "worktree-return-finished"
	WorktreeContentsRead      = "worktree-contents-read"
	NativeBuildCachePruned    = "native-build-cache-pruned"
	TenderWorktreeReturnEnded = "tender-worktree-return-ended"

	PIDLockTaken                   = "pid-lock-taken"
	DaemonEnrollmentLoaded         = "daemon-enrollment-loaded"
	PRPollSaving                   = "pr-poll-saving"
	DaemonStartupRecovery          = "daemon-startup-recovery"
	DaemonTerminalsFound           = "daemon-terminals-found"
	DaemonTerminalHostSilent       = "daemon-terminal-host-silent"
	ModuleProgramLaunched          = "module-program-launched"
	ModuleProgramEnded             = "module-program-ended"
	ModuleCallAwaitsEnd            = "module-call-awaits-end"
	DaemonGitHubHostDiscovery      = "daemon-github-host-discovery"
	DaemonGitHubHostRegistered     = "daemon-github-host-registered"
	AutomationRecoveryAwaitsGitHub = "automation-recovery-awaits-github"
	RecoverableAgentsReviving      = "recoverable-agents-reviving"
	AttachRevivePending            = "attach-revive-pending"
	LaunchAwaitsPluginHarness      = "launch-awaits-plugin-harness"
	LaunchSessionStored            = "launch-session-stored"
	LaunchStepRunning              = "launch-step-running"
	LaunchTerminalStarted          = "launch-terminal-started"
	LaunchCloseWaiting             = "launch-close-waiting"
	DaemonInitialStateBuilt        = "daemon-initial-state-built"
	SessionInputPlacing            = "session-input-placing"
	SessionInputPasteGap           = "session-input-paste-gap"
	SessionInputHanded             = "session-input-handed"
	SessionInputDelivering         = "session-input-delivering"
	ReturnedInputWaits             = "returned-input-waits"
	ClaudeModEnqueuing             = "claude-mod-enqueuing"
	ModelCallReportKept            = "model-call-report-kept"
	NoticeRunReportKept            = "notice-run-report-kept"
	RingPlacementAnswering         = "ring-placement-answering"
	PeerMessageSaved               = "peer-message-saved"
	InboxRingRecorded              = "inbox-ring-recorded"
	InboxRingSettled               = "inbox-ring-settled"
	TenderDirectoryInspecting      = "tender-directory-inspecting"
	SessionInputLaneContended      = "session-input-lane-contended"
	CodexReplyDelivering           = "codex-reply-delivering"
	CompactingClosePlacing         = "compacting-close-placing"
	CompactingCloseFinishing       = "compacting-close-finishing"
	SessionSnoozeArrived           = "session-snooze-arrived"
	SessionSnoozeDecided           = "session-snooze-decided"
	SessionTeardownPrepared        = "session-teardown-prepared"
	SessionTeardownKilling         = "session-teardown-killing"
	SessionTeardownFinished        = "session-teardown-finished"
	AgentCloseDrained              = "agent-close-drained"
	SessionCloseReleasing          = "session-close-releasing"
	SessionCloseReleased           = "session-close-released"
	SessionExitObserved            = "session-process-exit-observed"
	AgentTerminalStarted           = "agent-terminal-started"
	SessionRespawned               = "session-respawned"
	ServerFeedBaselined            = "server-feed-baselined"
	ServerSubagentFeedBaselined    = "server-subagent-feed-baselined"
	TerminalStarting               = "terminal-starting"
	TerminalOpenCommandAtPrompt    = "terminal-open-command-at-prompt"
	TerminalOpenCommandTyped       = "terminal-open-command-typed"
	TerminalRuntimeEnding          = "terminal-runtime-ending"
	SessionAgentReloadAttempted    = "session-agent-reload-attempted"
	AgentLaunchCommitReporting     = "agent-launch-commit-reporting"
	AgentLaunchActivating          = "agent-launch-activating"
	MonitorStartBinding            = "monitor-start-binding"
	ConversationReadinessProbed    = "conversation-readiness-probed"
	ConversationCandidateTurn      = "conversation-candidate-turn"
	MonitorViewApplying            = "monitor-view-applying"
	MonitorRuntimeSaving           = "monitor-runtime-saving"
	MonitorRuntimeSaved            = "monitor-runtime-saved"
	MonitorViewReacting            = "monitor-view-reacting"
	ConversationDecision           = "conversation-decision"
	ConversationOwnerResolved      = "conversation-owner-resolved"
	ConversationObserved           = "conversation-observed"
	ConversationMoveSaved          = "conversation-move-saved"
	ConversationInputLookup        = "conversation-input-lookup"
	ConversationCandidateBound     = "conversation-candidate-bound"
	ConversationCandidateStart     = "conversation-candidate-start"
	TranscriptUsageRead            = "transcript-usage-read"
	TranscriptUsageDraining        = "transcript-usage-draining"
	TranscriptPageResolved         = "transcript-page-resolved"
	MemberRetiredClearClose        = "member-retired-clear-close"
	ConversationDropped            = "conversation-dropped"
	ConversationReportReady        = "conversation-report-ready"
	ConversationApplyAwaited       = "conversation-apply-awaited"
	ConversationSettled            = "conversation-settled"
	InputPlacementAwaited          = "input-placement-awaited"
	InboxDeliveryAwaited           = "inbox-delivery-awaited"
	OutpostConversationApplied     = "outpost-conversation-applied"
	PtyExitAccepted                = "pty-exit-accepted"
	AdapterTerminalStarting        = "adapter-terminal-starting"
	PtyExitOwnerResolved           = "pty-exit-owner-resolved"
	PtyExitRuntimeRemoved          = "pty-exit-runtime-removed"
	PtyExitHandled                 = "pty-exit-handled"
	DelegationLaunchRecovering     = "delegation-launch-recovering"
	DelegationSpawning             = "delegation-spawning"
	CodexServerExitHandled         = "codex-server-exit-handled"
	CodexInitialRestartRead        = "codex-initial-restart-read"
	CodexTurnStarting              = "codex-turn-starting"
	TerminalExitReconciled         = "terminal-exit-reconciled"
	CopyBatchStaged                = "copy-batch-staged"
	CopyBatchApplied               = "copy-batch-applied"
	OutboxSessionRead              = "outbox-session-read"
	FileStaged                     = "file-staged"
	FilesForgotten                 = "files-forgotten"
	FileCopyKept                   = "file-copy-kept"
	OutboxSessionApplied           = "outbox-session-applied"
	OutboxApprovalRulesApplied     = "outbox-approval-rules-applied"
	SessionLinkSetting             = "session-link-setting"
	TerminalCopyApplied            = "terminal-copy-applied"
	NotebookStreamOpen             = "notebook-stream-open"
	NotebookReportSent             = "notebook-report-sent"
	MachineVitalsDisksReading      = "machine-vitals-disks-reading"
	RepositoryCloneStarting        = "repository-clone-starting"
	OutpostsListBuilt              = "outposts-list-built"
	OutpostBridgeAccept            = "outpost-bridge-accept"
	OutpostBridgeLost              = "outpost-bridge-lost"
	OutpostRemoveClosingSession    = "outpost-remove-closing-session"
	HomeMoveFinished               = "home-move-finished"
	HomeMoveChecking               = "home-move-checking"
	HomeMoveTargetInstallingUnit   = "home-move-target-installing-unit"
	OutpostAdoptionDeferred        = "outpost-adoption-deferred"
	OutpostViewsSending            = "outpost-views-sending"
	OutpostBridgeDialed            = "outpost-bridge-dialed"
	NotebookStreamError            = "notebook-stream-error"
	NotebookStreamErrorHandled     = "notebook-stream-error-handled"
	BridgeConnectionClosed         = "bridge-connection-closed"
	BridgeChannelOpening           = "bridge-channel-opening"
	ForwardChannelOpening          = "forward-channel-opening"
	RemoteInputAnswered            = "remote-input-answered"
	BridgeSendQueued               = "bridge-send-queued"
	HomeForwardFailed              = "home-forward-failed"
	OutpostMachineRead             = "outpost-machine-read"
	ClassifierVerdictReached       = "classifier-verdict-reached"
	ClassifierVerdictApplied       = "classifier-verdict-applied"
	SessionResolverPass            = "session-resolver-pass"
	ProgramSettledRecorded         = "program-settled-recorded"
	EnsureFoundNoListener          = "ensure-found-no-listener"
	UpdateApplyFinished            = "update-apply-finished"
	UpdateOutpostsStaged           = "update-outposts-staged"
	HomeUpdateSwitched             = "home-update-switched"
	HomeUpdateStaging              = "home-update-staging"
	HomeUpdateStaged               = "home-update-staged"
	HomeBridged                    = "home-bridged"
	OutpostUpdateSwitched          = "outpost-update-switched"
	OutpostUpdateShown             = "outpost-update-shown"
	UpdateRunFinished              = "update-run-finished"
	OutpostRecoveryReported        = "outpost-recovery-reported"
	OutpostRecoveryStarted         = "outpost-recovery-started"
	OutpostRecoveryApplied         = "outpost-recovery-applied"
	AskTerminalsSettling           = "ask-terminals-settling"
	AskTerminalsSettled            = "ask-terminals-settled"
	ForwardSocketCreated           = "forward-socket-created"
	ArrangementProjection          = "arrangement-projection"
	ProfileActionRan               = "profile-action-ran"
	DatabaseBackupStarting         = "database-backup-starting"
	DatabaseBackupCopied           = "database-backup-copied"
	AutomationRunReserved          = "automation-run-reserved"
	RoutinePromptPlaced            = "routine-prompt-placed"
	RoutineResultHanding           = "routine-result-handing"
	RoutineResultPlaced            = "routine-result-placed"
	RoutineRunFailing              = "routine-run-failing"
	RoutineRunAnnounced            = "routine-run-announced"
	AutomationReviewBatchSettled   = "automation-review-batch-settled"
	AutomationAgentStarted         = "automation-agent-started"
	AutomationRunFinalizing        = "automation-run-finalizing"
	RemoteRecentRecorded           = "remote-recent-recorded"
	KittyImageRequested            = "kitty-image-requested"
	PtySizeOwnerChecked            = "pty-size-owner-checked"
	PtySizesReleased               = "pty-sizes-released"
	HomeGatewayScreenCaptured      = "home-gateway-screen-captured"
	HomeGatewayPhoneBehind         = "home-gateway-phone-behind"
	RetiredSkillChecked            = "retired-skill-checked"
	AttachmentRowRead              = "attachment-row-read"
	AttachmentOwnerChecked         = "attachment-owner-checked"
	AskFilesDiscarding             = "ask-files-discarding"
	AskAmendmentImagesWritten      = "ask-amendment-images-written"
	ChatWatchCarried               = "chat-watch-carried"
	ChatRowsRead                   = "chat-rows-read"
	ChatPictureCopying             = "chat-picture-copying"
	ChatBatchCommitting            = "chat-batch-committing"
	ChatBatchCommitted             = "chat-batch-committed"
	ChatHearing                    = "chat-hearing"
	ChatLineWritten                = "chat-line-written"
	StreamJSONBatchCommitting      = "stream-json-batch-committing"
	StreamJSONBatchCommitted       = "stream-json-batch-committed"
	StreamJSONModelNoted           = "stream-json-model-noted"
	AttnxModelNoted                = "attnx-model-noted"
	AttnxSessionLost               = "attnx-session-lost"
	ACPPromptOwed                  = "acp-prompt-owed"
	OpenCodeServerAsking           = "opencode-server-asking"
	OpenCodeServerIdle             = "opencode-server-idle"
	ChatRunEndReported             = "chat-run-end-reported"
	ChatAgentEnded                 = "chat-agent-ended"
	ChatAgentEndHandled            = "chat-agent-end-handled"
	ChatSwitchLeaving              = "chat-switch-leaving"
	ChatSwitchParked               = "chat-switch-parked"
	ChatSwitchLeft                 = "chat-switch-left"
	ChatSwitchSaved                = "chat-switch-saved"
	ChatSwitchHeld                 = "chat-switch-held"
	ChatSwitchDone                 = "chat-switch-done"
	ChatSwitchAwaitsInput          = "chat-switch-awaits-input"
	PhonePushSent                  = "phone-push-sent"
	MachineAnswered                = "machine-answered"
	SharedCallJoined               = "shared-call-joined"
	ModuleAwaitsTurn               = "module-awaits-turn"
	ClientCommandAwaitsRoom        = "client-command-awaits-room"
)

type armed struct {
	socket string
	mu     sync.Mutex
	points map[string]bool
	asked  bool
}

var load = sync.OnceValue(func() *armed {
	names, socket := os.Getenv(EnvPoints), os.Getenv(EnvSocket)
	if names == "" || socket == "" {
		return nil
	}
	a := &armed{socket: socket, points: map[string]bool{}}
	for _, name := range strings.Split(names, ",") {
		if name = strings.TrimSpace(name); name == Every {
			a.asked = true
		} else if name != "" {
			trimmed := strings.TrimSuffix(name, Every)
			a.points[trimmed] = trimmed != name
		}
	}
	return a
})

type Route interface {
	Hold(name string, failed error)
	Armed() []string
}

var inProcess atomic.Pointer[Route]

func InProcess(route Route) (restore func(), err error) {
	if !inProcess.CompareAndSwap(nil, &route) {
		return nil, fmt.Errorf("pausepoint: a route is already installed with points %v; one in-process route per process", (*inProcess.Load()).Armed())
	}
	return func() { inProcess.CompareAndSwap(&route, nil) }, nil
}

func At(name string) {
	reach(name, nil)
}

func Done(name string, err error) {
	reach(name, err)
}

func reach(name string, failed error) {
	if route := inProcess.Load(); route != nil {
		(*route).Hold(name, failed)
		return
	}
	if a := load(); a != nil {
		a.pause(name, failed)
	}
}

func (a *armed) pause(name string, failed error) {
	a.mu.Lock()
	every, armed := a.points[name]
	if !every {
		delete(a.points, name)
	}
	a.mu.Unlock()
	if !armed && !a.asked {
		return
	}
	conn, err := net.Dial("unix", a.socket)
	if err != nil {
		return
	}
	defer conn.Close()
	if failed != nil {
		_, _ = fmt.Fprintf(conn, "%s %d %s %s\n", name, os.Getpid(), Failed, strconv.Quote(failed.Error()))
		return
	}
	if _, err := fmt.Fprintf(conn, "%s %d\n", name, os.Getpid()); err != nil {
		return
	}
	reader := bufio.NewReader(conn)
	for {
		line, err := reader.ReadString('\n')
		if err != nil || strings.TrimSpace(line) == Release {
			return
		}
	}
}
