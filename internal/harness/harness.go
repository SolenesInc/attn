package harness

import (
	"context"
	"encoding/json"
	"fmt"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/transcript"
	"iter"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/modeltiers"
)

// ID names a harness: a built-in's name, or the agent a plugin registered.
type ID = string

// Kind is a session's kind: what draws it, the harness in a terminal or attn as a chat.
type Kind = protocol.SessionKind

const (
	Terminal Kind = protocol.SessionKindTerminal
	Chat     Kind = protocol.SessionKindChat
)

// Kinds are every session kind, in the order a walk over a harness's adapters takes them.
var Kinds = []Kind{Terminal, Chat}

// Harness is who an agent is, the same in every kind of session, and the adapters that run it.
type Harness struct {
	ID          ID
	DisplayName string
	Logo        Logo
	// Provider is the account the harness answers through, under the id a chat adapter's server lists it by; zero when it answers through several or names none.
	Provider  Provider
	SkillDirs func(lookupEnv func(string) string, homeDir string) ([]string, error)
	// Owner is the plugin that registered the agent, or "" for a built-in harness.
	Owner string
	// Terminal runs the harness in terminal sessions; nil when it runs in none.
	Terminal Adapter
	// Chat runs the harness in chats; nil when it runs in none.
	Chat ChatAdapter
}

// Adapter is the harness's adapter for sessions of kind k, or nil when it runs in none.
func (h Harness) Adapter(k Kind) Adapter {
	switch {
	case k == Terminal && h.Terminal != nil:
		return h.Terminal
	case k == Chat && h.Chat != nil:
		return h.Chat
	}
	return nil
}

// NewSessionKind is the kind of session a launch of the harness starts: its terminal adapter's, else its chat
// adapter's.
func (h Harness) NewSessionKind() Kind {
	if h.Terminal == nil && h.Chat != nil {
		return Chat
	}
	return Terminal
}

// Adapters are the harness's adapters by the kind each runs, in the order of Kinds.
func (h Harness) Adapters() iter.Seq2[Kind, Adapter] {
	return func(yield func(Kind, Adapter) bool) {
		for _, k := range Kinds {
			if a := h.Adapter(k); a != nil && !yield(k, a) {
				return
			}
		}
	}
}

// Adapter runs one harness in one kind of session: everything attn asks of it there.
type Adapter interface {
	Facts() AdapterFacts
	Health(ctx context.Context) Health
	Models(ctx context.Context) (Models, error)
	// Plan decides, at the home and before anything starts, where the launch's conversation runs.
	Plan(req LaunchRequest) (Planned, error)
	Launch(ctx context.Context, req LaunchRequest) (Command, error)
	Conversation(s SessionFacts) Conversation
	// End runs once after a close commits, for a session whose conversation lives in the harness's server.
	End(ctx context.Context, e Ending)
	Terminal(t TerminalID, e TerminalEvent)
	Start(ctx context.Context) error
	Recover(ctx context.Context, point RecoverPoint)
	SettingChanged(key string)
	// Released: no session of profile uses the harness's server any more, unless one still does.
	Released(profile string)
	Stop()
	Conversations() ConversationStore
}

// LaunchRequest is one launch of a session's harness.
type LaunchRequest struct {
	Reason   Reason
	Session  SessionID
	Terminal TerminalID
	// Lifetime, for Plan, is the one stored for an open session the launch brings back, or "" for a session that starts. For Launch it is what Plan decided.
	Lifetime      Lifetime
	Profile       string
	Dir           string
	Label         string
	Cols, Rows    uint16
	Conversation  string
	Picker        bool
	InitialPrompt string
	Options       LaunchOptions
	Executable    string
	Unattended    launchcontract.UnattendedLaunchSpec
	Guidance      prompts.Launch
	AwarenessDirs []string
	Trust         *RepositoryTrust
	Note          json.RawMessage
	// Lifecycle names this run of the terminal, minted before the launch.
	Lifecycle string
	// Owner is the Harness.Owner the home planned the launch with.
	Owner string
}

func (r LaunchRequest) Normalize(facts AdapterFacts) LaunchRequest {
	if !r.Unattended.IsZero() {
		r.Options.AutoApprove = true
		r.Options.Model, r.Options.Effort = r.Unattended.Model, r.Unattended.Effort
	}
	if !facts.Options.Resume {
		r.Conversation, r.Picker = "", false
	}
	return r
}

// Reason is why a terminal launches the harness.
type Reason string

const (
	Start Reason = "start"
	// Resume brings back a session that ran before, or picks up a conversation.
	Resume Reason = "resume"
	Reload Reason = "reload"
)

// LaunchOptions are the options a launch asks of the harness.
type LaunchOptions struct {
	Yolo        bool
	AutoApprove bool
	Model       string
	Effort      string
	ContextCap  int
}

// RepositoryTrust names the repositories whose folders an automation may trust for the harness.
type RepositoryTrust struct {
	KnownOrigins []string
}

// Command is what the terminal runs. Dir is the folder the harness asks for, or "" for the session's.
type Command struct {
	Argv, Env    []string
	Dir          string
	LoginShell   bool
	Executable   string
	TitleSignals TitleKind
}

// FixableError is a launch refusal the user can fix in the named folder, as an automation shows it.
type FixableError struct {
	Message string
	Fix     Fix
}

type Fix struct {
	Harness ID
	Dir     string
}

func (e *FixableError) Error() string { return e.Message }

// Keeper is the optional part of a harness whose conversations attn keeps copies of.
type Keeper interface {
	// ConversationFiles maps each conversation to its transcript first, then the files that travel with it.
	ConversationFiles(ids []string) map[string][]string
	// ClassifyFile says what a file, named relative to the harness home, is to a conversation's copy.
	ClassifyFile(id, name string) KeptFile
}

// KeptFile is what a file is to a kept conversation.
type KeptFile uint8

const (
	KeptFileNone KeptFile = iota
	KeptFileMain
	KeptFileAuxiliary
)

// Trust is the optional part of a harness that can trust a folder ahead of a launch there.
type Trust interface {
	TrustFolder(dir string) error
}

// Renamer is the optional part of a harness whose server mirrors a session's name.
type Renamer interface {
	Rename(session SessionID, label string)
}

// Planned is what Plan decided for a launch.
type Planned struct {
	Lifetime Lifetime
	// Conversation is what the launch records as its session's conversation before it runs, so the harness's first report of it is never a move.
	Conversation LaunchConversation
}

// LaunchConversation is a launch's conversation as its plan knows it. The zero value leaves the session's stored conversation as it is.
type LaunchConversation struct {
	id      string
	cleared bool
}

// ConversationIs names the conversation the launch runs.
func ConversationIs(id string) LaunchConversation { return LaunchConversation{id: id} }

// ConversationCleared is a launch whose conversation is not known yet and is not the stored one.
var ConversationCleared = LaunchConversation{cleared: true}

// Recorded is the conversation to record, and whether the launch records one at all; "" with true clears it.
func (c LaunchConversation) Recorded() (string, bool) {
	return c.id, c.id != "" || c.cleared
}

// RecoverPoint is a step of the daemon's start at which a harness brings back what it ran before.
type RecoverPoint uint8

const (
	// RecoverProcesses: the terminals are back, and sessions are not reconciled yet.
	RecoverProcesses RecoverPoint = iota
	// RecoverViews: sessions are reconciled, and their monitors are not started yet.
	RecoverViews
	// RecoverMonitors: startup recovery is over.
	RecoverMonitors
)

// ConversationStore is where a harness keeps its conversations.
type ConversationStore interface {
	// Check answers for each conversation whether a resume could pick it up.
	Check(ctx context.Context, refs []ConversationRef) map[ConversationRef]Availability
	// Prepare readies a conversation for a resume; ready means a resume can read it now.
	Prepare(ctx context.Context, ref ConversationRef) (ready bool, err error)
	// Admit refuses a conversation that another profile or harness holds open.
	Admit(ref ConversationRef) error
	// Page reads one page of a conversation's events from cursor.
	Page(ctx context.Context, ref ConversationRef, cursor string, limit int) (transcript.EventPage, error)
	// LastReply is the conversation's last assistant message, cut to its last max characters.
	LastReply(ctx context.Context, ref ConversationRef, max int) (string, error)
	// Window is the conversation's recent assistant messages, and whether it has any to read.
	Window(ctx context.Context, ref ConversationRef) (AssistantWindow, bool)
	// Activity answers the activity line's reads: kind is head, modified or events.
	Activity(ctx context.Context, ref ConversationRef, kind, cursor string) (protocol.TranscriptActivityResult, error)
	// Version is the harness version that wrote the conversation, or "".
	Version(ref ConversationRef) string
	// Locate is the conversation's transcript file: ref.Path resolved, else found by ref.ID; "" when the harness keeps none.
	Locate(ref ConversationRef) string
	// IDFromPath is the conversation a transcript file holds, or "".
	IDFromPath(path string) string
}

// HeldElsewhere refuses a conversation an open session of another harness holds, such as a Codex thread a chat runs
// that a terminal Codex asks to resume: two agents must never run one conversation at once.
func HeldElsewhere(sessions HostSessions, id ID, conversation string) error {
	for _, holder := range sessions.Holding(conversation) {
		if s := sessions.Get(holder); s != nil && ID(s.Agent) != id {
			return fmt.Errorf("conversation %s is open in session %s of %s; close it there before opening it in %s", conversation, holder, s.Agent, id)
		}
	}
	return nil
}

// AssistantWindow is a conversation's recent assistant messages.
type AssistantWindow struct {
	Status   protocol.SessionMessageWindowStatus
	Messages []transcript.AssistantMessage
	Report   transcript.AssistantWindowReport
	Detail   string
}

// ConversationRef names one conversation of a session.
type ConversationRef struct {
	Harness    ID
	Session    SessionID
	Profile    string
	Host       string
	Dir        string
	DirMissing bool
	ID         string
	Path       string
	Lifetime   Lifetime
}

// Availability is whether a resume could pick a conversation up, and why not.
type Availability struct {
	Resumable   bool
	Reason      string
	CheckFailed bool
	OutpostLost bool
}

// Provider is an account a harness answers through, as people know it.
type Provider struct {
	ID   string
	Name string
	Logo Logo
}

// AdapterFacts are how an adapter runs its harness, constant for a built-in and fixed by the registration for a plugin.
type AdapterFacts struct {
	Options    Options
	Executable Executable
	Tiers      map[modeltiers.Tier]ModelChoice
	CrewModel  string
	Signals    Signals
	Recovery   Recovery
	// ModelDiscovery is whether the harness can list the models it offers.
	ModelDiscovery bool
	// Activity is whether attn can read the harness's conversations to write activity lines.
	Activity bool
	// AgentTools is whether every launch hands the agent attn's tools while attn serves them, so attn's texts to the agent name commands as calls. A launch through a harness's server gets the tools only once that server has registered them, so a server-bound harness leaves it false.
	AgentTools bool
	// ToolImages is whether the harness gives its model the images in a tool's result, so attn's tools answer with pictures.
	ToolImages bool
	// ConversationIsSession: a launch that names no conversation starts one with the session's own id.
	ConversationIsSession bool
	// ScrollToBottom is the input that brings the harness's own scrolled view back to its latest output after a client scrolled it with wheel reports; "" when it has none, and the client sends as many wheel-downs as it sent wheel-ups.
	ScrollToBottom string
	// ServerTerminal is the terminal a session's monitor is anchored on while its conversation runs in the harness's server. Nil for a harness with no server.
	ServerTerminal func(profile string) TerminalID
	// Caller names the environment variables a server-backed harness sets for its tool callers.
	Caller CallerEnv
}

// Lifetime is where a session's conversation runs: in its terminal's process, or in a server that outlives the terminal.
type Lifetime string

const (
	InTerminal Lifetime = "terminal"
	InServer   Lifetime = "server"
)

// Recovery is who keeps a session whose terminal is lost: attn, from the terminal's last claim, or the harness's server.
type Recovery uint8

const (
	ByTerminal Recovery = iota
	ByServer
)

// Signals are what a harness tells attn about its turns, and how long its terminal's signals stay fresh.
type Signals struct {
	TurnStarts     TurnStarts
	StateAuthority StateAuthority
	// Heartbeat is how long the terminal's last sign of work counts as working.
	Heartbeat time.Duration
	// ReviewerDwell holds a settled state while a reviewer in the loop may still answer.
	ReviewerDwell time.Duration
	// ReportsTools: the harness reports its tool use, so the agent is not asked to report its pull requests.
	ReportsTools bool
	// ReportsBackgroundTasks: the harness's stops list the background tasks it left running.
	ReportsBackgroundTasks bool
	// ReportsSteps: the harness reports each step of a run as it finishes, so a working agent that reports none has stopped moving.
	ReportsSteps bool
	// ConfirmsFirstTurn: an automation waits for the harness's first report before it counts as delivered.
	ConfirmsFirstTurn bool
	// Titles is which of attn's title parsers reads the terminal's titles.
	Titles TitleKind
	// StopsReadable: a stop's last assistant message can be read from the harness's transcript.
	StopsReadable bool
	// StopsClassified: attn's classifier judges a stop whose verdict the harness does not state.
	StopsClassified bool
	// ForgetsRecoveredClaim: after a daemon restart, the terminal's last waiting or approval claim says nothing.
	ForgetsRecoveredClaim bool
	// LaunchesWorking: the harness reports no state, so a launching session counts as working at once.
	LaunchesWorking bool
	// ForkStart is the SessionStart source with which the harness reports that its terminal moved to a fork of the conversation it held; empty when no source means that.
	ForkStart string
}

// TitleKind names one of attn's terminal-title parsers; TitlesNone reads no titles.
type TitleKind string

const (
	TitlesNone   TitleKind = ""
	TitlesClaude TitleKind = "claude-titles"
	TitlesCodex  TitleKind = "codex-titles"
)

// TurnStarts says whether the harness announces a turn's start or attn infers it.
type TurnStarts uint8

const (
	TurnStartsInferred TurnStarts = iota
	TurnStartsReported
)

// StateAuthority says who sets a session's state while its harness runs.
type StateAuthority uint8

const (
	StateByResolver StateAuthority = iota
	StateByHarness
)

// ModelChoice is a model and the effort it runs at.
type ModelChoice struct {
	Model  string
	Effort string
}

// Executable is how attn finds a harness's program when no setting names one: an env variable, then a default name. Empty for a harness that resolves its own.
type Executable struct {
	Default string
	Env     string
	Own     string
}

// OwnPrograms is the folder of what attn downloaded for harness id, in the data folder dataDir.
func OwnPrograms(dataDir string, id ID) string {
	return filepath.Join(dataDir, "programs", string(id))
}

// OwnProgram is where the program exe that attn downloaded for harness id runs from.
func OwnProgram(dataDir string, id ID, exe Executable) string {
	return filepath.Join(OwnPrograms(dataDir, id), exe.Own)
}

// Options are the launch options a harness takes.
type Options struct {
	Resume                bool
	Yolo                  bool
	AutoApprove           bool
	AutoApproveUnreviewed bool
	AutomationExecutable  bool
	InitialPrompt         bool
	LaunchInstructions    bool
	ModelPin              bool
	EffortPin             bool
	ContextCap            bool
	Picker                bool
	// Advisor: a launch can name a second model the agent consults.
	Advisor bool
}

// Request is the launch options a caller asks of a harness.
type Request struct {
	InitialPrompt        bool
	Model                bool
	Effort               bool
	Yolo                 bool
	AutoApprove          bool
	AutomationExecutable bool
	ContextCap           bool
	Advisor              bool
}

// Accept refuses the first option in r that the harness's adapter of facts f does not take.
func (h Harness) Accept(f AdapterFacts, r Request) error {
	for _, option := range []struct {
		asked, taken bool
		refusal      string
	}{
		{r.InitialPrompt, f.Options.InitialPrompt, "does not support initial prompts"},
		{r.Model, f.Options.ModelPin, "does not support model pins"},
		{r.Effort, f.Options.EffortPin, "does not support effort pins"},
		{r.Yolo, f.Options.Yolo, "does not support yolo launches"},
		{r.AutoApprove, f.Options.AutoApprove, "does not support automation automatic approval"},
		{r.ContextCap, f.Options.ContextCap, "takes no context-window cap"},
		{r.Advisor, f.Options.Advisor, "takes no advisor model"},
	} {
		if option.asked && !option.taken {
			return fmt.Errorf("agent %q %s", h.ID, option.refusal)
		}
	}
	if r.AutomationExecutable && !f.Options.AutomationExecutable {
		return protocol.Refuse(protocol.RefusalInvalidInput, "launch.executable cannot be set for %s: every %s session runs on its profile's shared app server; set %s_terminal_executable with {attn settings set %s_terminal_executable <path>} instead", h.ID, h.DisplayName, h.ID, h.ID)
	}
	return nil
}

// Models are the models a harness offers now, with a sentence on where the list comes from.
type Models struct {
	List   []protocol.HarnessModel
	Detail string
}

// Installation says whether the harness can run on this machine now.
type Installation uint8

const (
	// Unknown: attn cannot tell yet, as while the login environment is captured.
	Unknown Installation = iota
	Installed
	Missing
)

// Health is whether the harness can start a session now, and whether attn offers it for new ones.
type Health struct {
	Installation Installation
	Offered      bool
	Executable   string
	Reason       string
}

// NoModelDiscovery is the models answer of a harness that cannot list its models.
var NoModelDiscovery = Models{Detail: "This harness does not expose model discovery. Add an exact model or use its default."}

func NoCompaction(id ID) error {
	return fmt.Errorf("attn has no way to compact a %s session; close without --compact", id)
}
