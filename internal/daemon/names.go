// Package daemon names what the wire and stack tests step, fire or answer in the Rust daemon. rust/attnd holds the
// values.
package daemon

import (
	"time"

	"github.com/victorarias/attn/internal/stepclock"
)

const (
	AttentionElapsedTimer       stepclock.Name = "attention_elapsed"
	AttentionNoticeTimer        stepclock.Name = "attention_notice"
	AttentionStopTimer          stepclock.Name = "attention_stop"
	BackupTimer                 stepclock.Name = "daemon-backup"
	BracketedPasteGraceTimer    stepclock.Name = "bracketed-paste-grace"
	BroutAttemptTimer           stepclock.Name = "brout_attempt"
	ClaudeModReportRetryTimer   stepclock.Name = "claude-mod-report-retry"
	CodeNavIdleStopTimer        stepclock.Name = "code-nav-idle-stop"
	CompactOutcomeTripwireTimer stepclock.Name = "compact-outcome-tripwire"
	DelegationFirstTurnTimer    stepclock.Name = "delegation-first-turn"
	FileCachePruneTimer         stepclock.Name = "file-cache-prune"
	HomeRejoinTimer             stepclock.Name = "home-update-rejoin"
	LiveDocWriteOutTimer        stepclock.Name = "live-doc-write-out"
	MachineLoadTimer            stepclock.Name = "machine-load"
	ModelCallLimitTimer         stepclock.Name = "model-call-limit"
	NotebookFoldersRetryTimer   stepclock.Name = "notebook-folders-retry"
	NotebookStreamRetryTimer    stepclock.Name = "notebook-stream-retry"
	OutpostRejoinTimer          stepclock.Name = "outpost-update-rejoin"
	OutpostWorktreeReturnTimer  stepclock.Name = "outpost-worktree-return"
	PhonePushLinkWaitTimer      stepclock.Name = "phone-push-link-wait"
	PhonePushReleaseTimer       stepclock.Name = "phone-push-release"
	PIDLockReleaseTimer         stepclock.Name = "pid-lock-release"
	PluginHealthTimer           stepclock.Name = "plugin-health"
	PluginStartLimitTimer       stepclock.Name = "plugin-start-limit"
	PTYRecoveryRetryTimer       stepclock.Name = "pty-recovery-retry"
	StopHoldTimer               stepclock.Name = "inbox-stop-hold"
	TileDocumentPollTimer       stepclock.Name = "tile-document-poll"
	TileWaitTimer               stepclock.Name = "tile-wait"
)

const (
	AutomationScheduleTick = time.Minute
	BackupInterval         = 6 * time.Hour
	BracketedPasteGrace    = 2 * time.Second
	LiveDocForgetDelay     = time.Minute
	LiveDocWriteOutDelay   = 700 * time.Millisecond
	PIDLockReleaseTripwire = 5 * time.Second
	RoutedPickWithin       = time.Second
)

const ModuleProgramLineMax = 16 << 20

// The calls that a daemon answers over a bridge.
const (
	BridgeCall         = "call"
	BridgeCallCopy     = "copy"
	BridgeCallRecovery = "recover"
)
