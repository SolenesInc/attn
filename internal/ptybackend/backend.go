package ptybackend

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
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
	// Shell is the path of the shell a shell session runs, on the session's machine; empty runs the login shell.
	Shell       string
	AgentEnv    []string
	ExternalCWD string
	DaemonEnv   []string
	LifecycleID string

	LoginShellEnv []string

	AutoApprove   bool
	ApprovalRoute launchcontract.ApprovalRoute

	Model string

	Effort string

	ExecutionTarget string

	ContextWindowCap int

	UnattendedLaunch launchcontract.UnattendedLaunchSpec
}

func validateUnattendedSpawnOptions(opts SpawnOptions) error {
	if opts.ApprovalRoute != "" && !opts.ApprovalRoute.Valid() {
		return fmt.Errorf("invalid approval route %q", opts.ApprovalRoute)
	}
	launch := opts.UnattendedLaunch
	if launch.IsZero() {
		if opts.ApprovalRoute != "" {
			if want := launchcontract.ResolveApprovalRoute(opts.YoloMode, opts.AutoApprove, launch); opts.ApprovalRoute != want {
				return fmt.Errorf("approval route %q does not match effective launch route %q", opts.ApprovalRoute, want)
			}
		}
		return nil
	}
	if err := launch.Validate(); err != nil {
		return err
	}
	if !strings.EqualFold(strings.TrimSpace(opts.Agent), strings.TrimSpace(launch.Agent)) {
		return fmt.Errorf("unattended launch agent %q does not match spawn agent %q", launch.Agent, opts.Agent)
	}
	if opts.AutoApprove || strings.TrimSpace(opts.Model) != "" ||
		strings.TrimSpace(opts.Effort) != "" || strings.TrimSpace(opts.Executable) != "" {
		return errors.New("unattended launch policy must not be duplicated in spawn options")
	}
	if opts.ApprovalRoute != "" {
		if want := launchcontract.ResolveApprovalRoute(opts.YoloMode, opts.AutoApprove, launch); opts.ApprovalRoute != want {
			return fmt.Errorf("approval route %q does not match effective launch route %q", opts.ApprovalRoute, want)
		}
	}
	return nil
}

func (opts SpawnOptions) Validate() error {
	if strings.TrimSpace(opts.CWD) == "" {
		return errors.New("missing cwd")
	}
	if err := validateUnattendedSpawnOptions(opts); err != nil {
		return err
	}
	directory := opts.PTY().WorkingDirectory()
	info, err := os.Stat(directory)
	if err != nil {
		return fmt.Errorf("working directory %q: %w", directory, err)
	}
	if !info.IsDir() {
		return fmt.Errorf("working directory %q is not a directory", directory)
	}
	return nil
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
	// SessionID is the terminal id; the worker protocol predates terminals.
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

const runtimeLostSignal = "worker_unreachable"

func (e ExitInfo) RuntimeLost() bool {
	return e.Signal == runtimeLostSignal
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

type SessionLaunchParams struct {
	Recorded         bool
	YoloMode         bool
	ApprovalRoute    launchcontract.ApprovalRoute
	Executable       string
	ClaudeExecutable string
	CodexExecutable  string
	Model            string
	Effort           string
	UnattendedLaunch launchcontract.UnattendedLaunchSpec
}

type SessionLaunchParamsProvider interface {
	SessionLaunchParams(ctx context.Context, id harness.TerminalID) (SessionLaunchParams, error)
}

type WorkerProcessProvider interface {
	WorkerPIDs(ctx context.Context) map[string]int
}

// ShellProcessProvider maps each terminal to the pid of the process its PTY runs.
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
