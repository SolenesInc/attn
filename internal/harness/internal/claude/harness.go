package claude

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/marks"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/transcript"
)

type claudeHarness struct {
	host harness.Host
	mod  *claudeMod
	cli  *discoveredCLI
}

func New(host harness.Host) harness.Adapter { return newClaudeHarness(host) }

func newClaudeHarness(host harness.Host) claudeHarness {
	return claudeHarness{host: host, mod: newClaudeMod(host), cli: &discoveredCLI{}}
}

func (claudeHarness) Facts() harness.AdapterFacts { return Facts() }

// Claude Code 2.1.332 binds ctrl+End to scroll:bottom. Its wheel scroll speeds up with the events' timing and drops the first event after a turn, so equal wheel-downs left it 9 to 28 lines short in 3 of 3 runs on an Android phone.
const claudeScrollToBottom = "\x1b[1;5F"

func Harness() harness.Harness {
	return harness.Harness{
		ID:          claudeID,
		DisplayName: claudeDisplayName,
		Logo:        marks.Claude,
		Provider:    harness.Provider{ID: "claude", Name: "Claude", Logo: marks.Claude},
		SkillDirs: func(_ func(string) string, homeDir string) ([]string, error) {
			return []string{filepath.Join(homeDir, ".claude", "skills")}, nil
		},
	}
}

func Facts() harness.AdapterFacts {
	return harness.ApplyCapabilityEnv(claudeID, harness.AdapterFacts{
		Options: harness.Options{
			Resume:               true,
			Yolo:                 true,
			AutoApprove:          true,
			AutomationExecutable: true,
			InitialPrompt:        true,
			LaunchInstructions:   true,
			ModelPin:             true,
			EffortPin:            true,
			ContextCap:           true,
			Picker:               true,
			Advisor:              true,
		},
		Executable: harness.Executable{Default: claudeDefaultExecutable, Env: claudeExecutableEnvVar},
		Tiers:      map[modeltiers.Tier]harness.ModelChoice{modeltiers.Light: {Model: "haiku"}, modeltiers.Standard: {Model: "sonnet"}, modeltiers.Deep: {Model: "opus"}},
		CrewModel:  "fable",
		Signals: harness.Signals{
			TurnStarts:             harness.TurnStartsReported,
			Heartbeat:              1500 * time.Millisecond,
			ReportsTools:           true,
			ReportsBackgroundTasks: true,
			ReportsSteps:           true,
			Titles:                 harness.TitlesClaude,
			StopsReadable:          true,
			StopsClassified:        true,
			ForkStart:              "fork",
		},
		ModelDiscovery:        true,
		Activity:              true,
		AgentTools:            true,
		ToolImages:            true,
		ConversationIsSession: true,
		ScrollToBottom:        claudeScrollToBottom,
	})
}

func (h claudeHarness) Reach(_ context.Context, s harness.SessionFacts) harness.Reach {
	if !h.mod.reachable(s.Terminal) {
		return harness.Reach{Reason: claudeModNotConnected}
	}
	return harness.Reach{Up: true}
}

func (claudeHarness) Terminal(harness.TerminalID, harness.TerminalEvent) {}

func (claudeHarness) End(context.Context, harness.Ending) {}

func (h claudeHarness) TrustFolder(dir string) error {
	return trustClaudeFolder(claudeConfigPath(harness.UserEnv(h.host)), dir)
}

func (claudeHarness) Plan(req harness.LaunchRequest) (harness.Planned, error) {
	conversation := harness.ResumedOrTerminal(req)
	if req.Conversation == "" && req.Picker {
		conversation = harness.ConversationCleared
	}
	return harness.Planned{Lifetime: harness.InTerminal, Conversation: conversation}, nil
}

func (h claudeHarness) Start(context.Context) error {
	if err := h.mod.serve(); err != nil {
		return fmt.Errorf("claude mod: live sessions take no input from attn, and new ones do not launch: %w", err)
	}
	return nil
}

func (h claudeHarness) Recover(_ context.Context, point harness.RecoverPoint) {
	if point == harness.RecoverMonitors {
		h.mod.expectModsToReconnect()
	}
}

func (claudeHarness) SettingChanged(string) {}

func (claudeHarness) Released(string) {}

func (h claudeHarness) Stop() { h.mod.close() }

func (h claudeHarness) Conversations() harness.ConversationStore { return h }

func (claudeHarness) Admit(harness.ConversationRef) error { return nil }

func (h claudeHarness) resumable(id string) bool {
	return strings.TrimSpace(id) != "" && transcript.FindClaudeTranscript(id) != ""
}

func (h claudeHarness) Check(_ context.Context, refs []harness.ConversationRef) map[harness.ConversationRef]harness.Availability {
	return h.host.Files().Check(refs, h.resumable)
}

func (h claudeHarness) Prepare(_ context.Context, ref harness.ConversationRef) (bool, error) {
	return h.host.Files().Ready(ref, h.resumable), nil
}

func (h claudeHarness) Health(context.Context) harness.Health {
	health := h.host.ExecutableHealth(claudeID, harness.Terminal, h.Facts().Executable, true)
	if found := h.cli.healthOf(health.Executable); found != "" && health.Installation == harness.Installed {
		health.Reason = found
	}
	return health
}

func (h claudeHarness) Page(ctx context.Context, ref harness.ConversationRef, cursor string, limit int) (transcript.EventPage, error) {
	return h.host.Files().Page(ctx, ref, cursor, limit)
}

func (h claudeHarness) LastReply(ctx context.Context, ref harness.ConversationRef, max int) (string, error) {
	return h.host.Files().LastReply(ctx, ref, max)
}

func (h claudeHarness) Window(ctx context.Context, ref harness.ConversationRef) (harness.AssistantWindow, bool) {
	return h.host.Files().Window(ctx, ref)
}

func (h claudeHarness) Activity(ctx context.Context, ref harness.ConversationRef, kind, cursor string) (protocol.TranscriptActivityResult, error) {
	return h.host.Files().Activity(ctx, ref, kind, cursor)
}

func (h claudeHarness) Version(ref harness.ConversationRef) string {
	path := h.host.Files().Path(ref)
	if path == "" {
		return ""
	}
	return transcript.ClaudeVersion(path)
}

func (h claudeHarness) Locate(ref harness.ConversationRef) string {
	if ref.Path != "" {
		return ref.Path
	}
	id := strings.TrimSpace(ref.ID)
	if id == "" || !h.Facts().Signals.StopsReadable {
		return ""
	}
	return strings.TrimSpace(transcript.FindClaudeTranscript(id))
}

func (h claudeHarness) IDFromPath(path string) string {
	return strings.TrimSpace(resumeSessionIDFromTranscriptPath(path))
}
