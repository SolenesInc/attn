package codex

import (
	"context"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/marks"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/transcript"
)

type codexHarness struct {
	host   harness.Host
	shared *codexShared
	trust  *sync.Mutex
}

func New(host func(owner string) harness.Host) harness.Adapter {
	return newCodexHarness(host(codexSharedTerminalOwner))
}

func newCodexHarness(host harness.Host) codexHarness {
	h := codexHarness{
		host:  host,
		trust: &sync.Mutex{},
	}
	h.shared = newCodexShared(host, h.Facts)
	host.RegisterClientCommand(protocol.CmdRestartSharedCodex, true, h.handleRestartSharedCodex)
	host.RegisterClientCommand(protocol.CmdInstallCodexUpdate, true, h.handleInstallCodexUpdate)
	host.RegisterSocketCommand(protocol.CmdCodexStatus, h.handleCodexStatus)
	host.RegisterSocketCommand(protocol.CmdCodexMachines, h.handleCodexMachines)
	host.RegisterSocketCommand(protocol.CmdCodexMachine, h.handleCodexMachine)
	host.RegisterSocketCommand(protocol.CmdRestartSharedCodex, h.handleRestartSharedCodexCLI)
	host.RegisterCatalogCommand("session instructions", command.Typed(h.runSessionInstructions))
	return h
}

func (codexHarness) Facts() harness.AdapterFacts { return Facts() }

// Harness is who Codex is.
func Harness() harness.Harness {
	return harness.Harness{
		ID:          codexID,
		DisplayName: codexDisplayName,
		Logo:        marks.Codex,
		Provider:    harness.Provider{ID: "openai", Name: "ChatGPT", Logo: marks.OpenAI},
		SkillDirs: func(_ func(string) string, homeDir string) ([]string, error) {
			return []string{filepath.Join(homeDir, ".agents", "skills")}, nil
		},
	}
}

// Facts are how the terminal adapter runs Codex.
func Facts() harness.AdapterFacts {
	return harness.ApplyCapabilityEnv(codexID, harness.AdapterFacts{
		Options: harness.Options{
			Resume:               true,
			Yolo:                 true,
			AutoApprove:          true,
			AutomationExecutable: false,
			InitialPrompt:        true,
			LaunchInstructions:   true,
			ModelPin:             true,
			EffortPin:            true,
			ContextCap:           true,
			Picker:               true,
		},
		Executable: harness.Executable{Default: codexDefaultExecutable, Env: codexExecutableEnvVar},
		Tiers:      map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "gpt-6-luna", Effort: "low"}, modeltiers.Standard: {Model: "gpt-6.1-terra"}, modeltiers.Deep: {Model: "gpt-6.1-sol"}},
		Signals: harness.Signals{
			TurnStarts:             harness.TurnStartsReported,
			Heartbeat:              500 * time.Millisecond,
			ReviewerDwell:          time.Minute,
			ReportsTools:           true,
			ReportsBackgroundTasks: false,
			ReportsSteps:           false,
			ConfirmsFirstTurn:      true,
			Titles:                 harness.TitlesCodex,
			StopsReadable:          true,
			StopsClassified:        true,
			ForgetsRecoveredClaim:  true,
		},
		ModelDiscovery:        true,
		Activity:              true,
		AgentTools:            true,
		ConversationIsSession: true,
		ServerTerminal:        codexServerTerminal,
		Caller:                harness.CallerEnv{Scope: SharedProfileEnv, Conversation: ThreadEnv},
	})
}

func (h codexHarness) Terminal(t harness.TerminalID, e harness.TerminalEvent) {
	switch e := e.(type) {
	case harness.Exited:
		h.shared.terminalExited(t, e)
	case harness.Dropped:
		h.shared.terminalDropped(t)
	case harness.Handed:
		h.shared.terminalMoved(t, e.Profile)
	case harness.Working:
		h.shared.checkWorkingSoon(e.Session)
	case harness.Restarting:
		h.shared.retireConnections(t)
	}
}

func (h codexHarness) Launch(_ context.Context, req harness.LaunchRequest) (harness.Command, error) {
	unattended := !req.Unattended.IsZero()
	if unattended {
		if err := h.refuseUnknownCodexFolder(req.Dir, req.Profile); err != nil {
			return harness.Command{}, err
		}
	}
	if err := h.shared.admit(req.Profile, req.Conversation); err != nil {
		return harness.Command{}, err
	}
	if req.Conversation != "" {
		if err := h.shared.restore(req.Profile, req.Conversation); err != nil {
			return harness.Command{}, err
		}
	}
	configured := req.Executable
	if configured == "" {
		configured = strings.TrimSpace(h.host.Setting(setting.TerminalExecutable.For(codexID)))
	}
	var remote, executable string
	var err error
	if req.Reason == harness.Reload {
		remote, executable, err = h.shared.relaunch(req.Terminal, req.Dir, req.Profile, unattended, configured)
	} else {
		remote, executable, err = h.shared.prepareLaunch(req.Terminal, req.Dir, req.Profile, unattended, configured)
	}
	if err != nil {
		return harness.Command{}, err
	}
	argv0 := executable
	if argv0 == "" {
		argv0 = codexDefaultExecutable
	}
	cmd := harness.DirectCommand(codexExecutableEnvVar, executable, buildArgs(argv0, req.Normalize(h.Facts()), remote), buildEnv(req, h.host.DaemonSocket(), launchenv.ActiveAttnExecutable()))
	cmd.Executable = executable
	cmd.TitleSignals = h.Facts().Signals.Titles
	return cmd, nil
}

func (h codexHarness) TrustFolder(dir string) error { return h.trustCodexFolder(dir) }

func (h codexHarness) Rename(session harness.SessionID, label string) {
	h.shared.renamed(session, label)
}

func (h codexHarness) Plan(req harness.LaunchRequest) (harness.Planned, error) {
	conversation := harness.ConversationCleared
	if req.Conversation != "" {
		conversation = harness.ConversationIs(req.Conversation)
	}
	return harness.Planned{Lifetime: harness.InServer, Conversation: conversation}, nil
}

func (h codexHarness) Start(context.Context) error {
	enqueue := h.host.RegisterCron(codexUpdateCheckKind, codexUpdateCheckInterval, true, h.shared.runUpdateCheck)
	h.shared.setEnqueueUpdateCheck(enqueue)
	return nil
}

func (h codexHarness) Recover(ctx context.Context, point harness.RecoverPoint) {
	switch point {
	case harness.RecoverProcesses:
		h.shared.recoverProcesses(ctx)
	case harness.RecoverViews:
		h.shared.recoverViews(ctx)
	}
}

func (h codexHarness) SettingChanged(key string) { h.shared.settingChanged(key) }

func (h codexHarness) Released(profile string) { h.shared.profileReleased(profile) }

func (h codexHarness) Stop() { h.shared.close() }

func (h codexHarness) Conversations() harness.ConversationStore { return h }

func (h codexHarness) Admit(ref harness.ConversationRef) error {
	return h.shared.admit(ref.Profile, ref.ID)
}

func (h codexHarness) resumable(id string) bool {
	return strings.TrimSpace(id) != "" && transcript.FindCodexTranscriptForResume(codexHome(harness.UserEnv(h.host)), id) != ""
}

func (h codexHarness) Check(_ context.Context, refs []harness.ConversationRef) map[harness.ConversationRef]harness.Availability {
	return h.host.Files().Check(refs, h.resumable)
}

func (h codexHarness) Prepare(_ context.Context, ref harness.ConversationRef) (bool, error) {
	if err := harness.HeldElsewhere(h.host.Sessions(), codexID, ref.ID); err != nil {
		return false, err
	}
	if err := h.shared.restore(ref.Profile, ref.ID); err != nil {
		return false, err
	}
	return h.host.Files().Ready(ref, h.resumable), nil
}

func (h codexHarness) End(_ context.Context, e harness.Ending) {
	h.shared.sessionClosed(e.Session, e.Profile, e.Released)
}

func (h codexHarness) Health(context.Context) harness.Health {
	return h.host.ExecutableHealth(codexID, harness.Terminal, h.Facts().Executable, true)
}

func (h codexHarness) Page(ctx context.Context, ref harness.ConversationRef, cursor string, limit int) (transcript.EventPage, error) {
	return h.host.Files().Page(ctx, ref, cursor, limit)
}

func (h codexHarness) LastReply(ctx context.Context, ref harness.ConversationRef, max int) (string, error) {
	return h.host.Files().LastReply(ctx, ref, max)
}

func (h codexHarness) Window(ctx context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	return h.host.Files().Window(ctx, ref)
}

func (h codexHarness) Activity(ctx context.Context, ref harness.ConversationRef, kind, cursor string) (protocol.TranscriptActivityResult, error) {
	return h.host.Files().Activity(ctx, ref, kind, cursor)
}

func (h codexHarness) Version(ref harness.ConversationRef) string {
	path := h.host.Files().Path(ref)
	if path == "" {
		return ""
	}
	return transcript.CodexVersion(path)
}

func (h codexHarness) Locate(ref harness.ConversationRef) string {
	if ref.Path != "" {
		return h.shared.transcriptPath(ref.Path)
	}
	id := strings.TrimSpace(ref.ID)
	if id == "" || !h.Facts().Signals.StopsReadable {
		return ""
	}
	return strings.TrimSpace(transcript.FindCodexTranscriptForResume(codexHome(harness.UserEnv(h.host)), id))
}

func (codexHarness) IDFromPath(string) string { return "" }
