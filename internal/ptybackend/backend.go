package ptybackend

import (
	"context"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/pty"
)

const (
	OutputEventKindOutput     = "output"
	OutputEventKindDesync     = "desync"
	OutputEventKindExit       = "exit"
	OutputEventKindResize     = "resize"
	OutputEventKindPlacements = "kitty_placements"
)

type SpawnOptions struct {
	HostName string
	ID       harness.TerminalID
	CWD      string
	Agent    string
	Label    string

	Cols uint16
	Rows uint16

	ResumeSessionID string
	ResumePicker    bool
	YoloMode        bool

	Theme pty.TerminalTheme

	Executable       string
	LaunchExecutable string

	ClaudeExecutable string
	CodexExecutable  string
	CodexRemote      string
	AgentLoginShell  bool
	TitleSignals     harness.TitleKind
	AgentArgv        []string
	Shell            string
	AgentEnv         []string
	ExternalCWD      string
	DaemonEnv        []string
	LifecycleID      string

	LoginShellEnv []string

	AutoApprove   bool
	ApprovalRoute launchcontract.ApprovalRoute

	Model string

	Effort string

	ContextWindowCap int

	UnattendedLaunch launchcontract.UnattendedLaunchSpec
}

type AttachInfo struct {
	LastSeq                    uint32
	Cols                       uint16
	Rows                       uint16
	PID                        int
	Running                    bool
	ExitCode                   *int
	ExitSignal                 *string
	GhosttySnapshot            []byte
	GhosttySnapshotFormat      string
	GhosttyBlocks              []pty.AttachBlockData
	GhosttyPlacements          []pty.KittyPlacement
	GhosttyScrollbackTruncated bool
}

type AttachOptions struct {
	OmitReplay bool
}

type OutputEvent struct {
	Kind       string
	Data       []byte
	Seq        uint32
	Reason     string
	Cols       uint16
	Rows       uint16
	XPixel     uint16
	YPixel     uint16
	Placements []pty.KittyPlacement
}

type ResizeResult struct {
	Changed       bool
	StreamOrdered bool
}

type SessionInfo struct {
	SessionID string
	Agent     string
	CWD       string

	Running bool
	State   string
	Title   string

	LastSignal    pty.Observation
	HasLastSignal bool

	Cols    uint16
	Rows    uint16
	PID     int
	LastSeq uint32

	ExitCode   *int
	ExitSignal *string
}

type Stream interface {
	Events() <-chan OutputEvent
	Close() error
}

type RecoveryReport struct {
	Recovered int
	Pruned    int
	Missing   int
	Failed    int
}

type ExitInfo struct {
	ID          harness.TerminalID
	ExitCode    int
	Signal      string
	LifecycleID string
}

type RuntimeLifecycleProvider interface {
	RuntimeLifecycle(id harness.TerminalID) (lifecycleID string, running bool)
}

type Backend interface {
	Spawn(ctx context.Context, opts SpawnOptions) error
	Attach(ctx context.Context, id harness.TerminalID, subscriberID string, opts ...AttachOptions) (AttachInfo, Stream, error)
	Input(ctx context.Context, id harness.TerminalID, data []byte) error
	PlaceInput(ctx context.Context, id harness.TerminalID, data []byte, within time.Duration) error
	Resize(ctx context.Context, id harness.TerminalID, cols, rows, xpixel, ypixel uint16) (ResizeResult, error)
	SetTheme(ctx context.Context, id harness.TerminalID, theme pty.TerminalTheme) error
	Kill(ctx context.Context, id harness.TerminalID, sig syscall.Signal) error
	Remove(ctx context.Context, id harness.TerminalID) error
	RemoveRuntime(ctx context.Context, id harness.TerminalID, lifecycleID string) error
	TerminalIDs(ctx context.Context) []harness.TerminalID
	Recover(ctx context.Context) (RecoveryReport, error)
	Shutdown(ctx context.Context) error
}

type LifecycleHooks interface {
	SetExitHandler(func(ExitInfo))
	SetStateHandler(func(id harness.TerminalID, obs pty.Observation))
}

type TitleHooks interface {
	SetTitleHandler(func(id harness.TerminalID, title string))
}

type SessionInfoProvider interface {
	SessionInfo(ctx context.Context, id harness.TerminalID) (SessionInfo, error)
}

type WorkerProcessProvider interface {
	WorkerPIDs(ctx context.Context) map[string]int
}

type ShellProcessProvider interface {
	ShellPIDs(ctx context.Context) map[string]int
}

type ScreenSnapshotProvider interface {
	ScreenSnapshot(ctx context.Context, id harness.TerminalID) (pty.ScreenSnapshotInfo, error)
}

type KittyImageProvider interface {
	KittyImage(ctx context.Context, id harness.TerminalID, imageID uint32) (pty.KittyImage, error)
}

type TerminalBuildProvider interface {
	SessionTerminalBuild(id harness.TerminalID) (format string, known bool)
}

type WorkerUpgrader interface {
	UpgradeWorker(ctx context.Context, id harness.TerminalID) error
}

type SessionLivenessProber interface {
	SessionLikelyAlive(ctx context.Context, id harness.TerminalID) (bool, error)
}

type RecoverableRuntime interface {
	Backend
	SessionInfoProvider
	SessionLivenessProber
}

type TerminalTextProvider interface {
	ReadText(ctx context.Context, id harness.TerminalID, mode string, lines int) (pty.ReadTextInfo, error)
	WaitBlock(ctx context.Context, id harness.TerminalID, params pty.WaitBlockParams) (pty.WaitBlockResult, error)
}
