package harness

import (
	"context"
	"fmt"
	"net"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/launchcontract"
	"github.com/victorarias/attn/internal/machinename"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/transcript"
)

type Host interface {
	Life() Life
	Logf(format string, args ...any)
	Events() Events
	Setting(s *setting.Setting) string
	// Secret is the value of a secret setting, of which Setting shows only where it is kept.
	Secret(ctx context.Context, s *setting.Setting) (string, error)
	LoginEnv() []string
	SpawnRoutingEnv() []string
	ServerTools(subject string) (AgentTools, bool)
	TerminalTools(t TerminalID) (AgentTools, bool)
	// ChatTools are attn's tools for a chat whose agent starts with shows, as BotChatShows gives it.
	ChatTools(s SessionID, shows string) (AgentTools, bool)
	PluginMCPServers() []MCPServer
	ExecutableHealth(id ID, kind Kind, exe Executable, offered bool) Health
	InvalidateModels(id ID, kind Kind, profile string)
	Sessions() HostSessions
	Files() FileConversations
	Terminals() HostTerminals
	Machines() ([]machinename.Machine, error)
	CallMachine(context.Context, protocol.Placed) (protocol.Response, error)
	RunInShellTile(ctx context.Context, host, profile, desktop, label, command string) (ran bool, err error)
	Records() ServerRecords
	Clock() Clock
	ListenAgentSocket(path string) (net.Listener, error)
	Executable(id ID, kind Kind, exe Executable, configured string) (string, error)
	RunBinary(ctx context.Context, binary string, args ...string) ([]byte, error)
	RegisterCron(kind string, interval time.Duration, runOnStart bool, fn func(context.Context) error) (enqueueNow func())
	Notifications() HostNotifications
	Profiles() HostProfiles
	ApprovalRules() HostApprovalRules
	Headless(task string, id ID, session protocol.SessionID) (OneShot, error)
	RegisterClientCommand(cmd string, blocksDuringRecovery bool, fn func(profile string, msg any) any)
	RegisterSocketCommand(cmd string, fn func(ctx context.Context, msg any) protocol.Response)
	RegisterCatalogCommand(name string, handler command.Handler)
	RegisterProfileSnapshot(s ProfileSnapshot) (changed func(profiles ...string))
	DataDir() string
	DaemonSocket() string
}

type Life interface {
	Go(name string, fn func()) bool
	Do(name string, fn func()) bool
	Hold(name string) (release func(), ok bool)
	Context() context.Context
}

type Clock interface {
	Now() time.Time
	Wall() time.Time
	NewTimer(name stepclock.Name, d time.Duration) stepclock.Timer
	AfterFunc(name stepclock.Name, d time.Duration, f func()) stepclock.Timer
	WithTimeout(ctx context.Context, name stepclock.Name, d time.Duration) (context.Context, context.CancelFunc)
}

type AgentTools struct {
	URL          string `json:"-"`
	Credential   string `json:"-"`
	Name         string `json:"name,omitempty"`
	Description  string `json:"description,omitempty"`
	Instructions string `json:"instructions,omitempty"`
}

type MCPServer struct {
	Name        string            `json:"name"`
	Description string            `json:"description,omitempty"`
	URL         string            `json:"url,omitempty"`
	Headers     map[string]string `json:"headers,omitempty"`
	Command     string            `json:"command,omitempty"`
	Args        []string          `json:"args,omitempty"`
	Env         map[string]string `json:"env,omitempty"`
}

// BotTold is how far a chat's agent has been told what others changed in its bot.
type BotTold struct {
	// Instructions is the version of the bot's instructions that the agent has, nil when attn knows of none.
	Instructions *int
	// RoutineChanges is the entry of the bot chat up to which the agent was told of changed routines, nil when attn knows
	// of none.
	RoutineChanges *int64
}

type HostSessions interface {
	Get(id SessionID) *protocol.Session
	List() []*protocol.Session
	Holder(profile, conversation string) SessionID
	StoredConversation(id SessionID) (conversation, path string)
	ConversationOwner(session SessionID, conversation string) SessionID
	Resolve(ref, profile string) (SessionID, error)
	Lifetime(id SessionID) (ID, Kind, Lifetime)
	Conversation(id SessionID) string
	Hidden(id SessionID) bool
	MirrorLabel(id SessionID)
	LaunchInfo(id SessionID, agent ID) SessionLaunchInfo
	// BotChatShows is the value of bot_chat_shows for a bot's own chat, and empty for every other session.
	BotChatShows(id SessionID) string
	Instructions(id SessionID, agentTools bool, launchMap, shows string) (string, int)
	InstructionsVersion(id SessionID, shows string) int
	// BotNotes are what a prompt says of the changes that others made to the session's bot since told, and what its agent
	// has been told with them.
	BotNotes(ctx context.Context, id SessionID, told BotTold) (notes []string, now BotTold)
	RefuseStart(id SessionID) error
	Reload(id SessionID, cols, rows int) error
	LaunchUnconfirmed(id SessionID, reason string)
	EnsureTranscriptWatcher(id SessionID, path string)
	StopHookReported(t TerminalID, transcriptPath string, running []protocol.BackgroundTask, scheduled int)
	FinishUsage(id SessionID)
	Remote(id SessionID) bool
	PrimaryTerminal(id SessionID) TerminalID
	Showing(t TerminalID) (SessionID, bool)
	ChannelUp(id SessionID) bool
	Evidence(id SessionID) (SessionEvidence, bool)
	TraceServerStatus(id SessionID, turn Turn, at time.Time)
	BeginLaunch(id SessionID, owner, run, route string)
	RestoreRun(id SessionID, run string)
}

type NoShellMarksError struct {
	Shell string
}

func (e NoShellMarksError) Error() string {
	return "shell " + e.Shell + " gives attn no command marks"
}

type ShellExitError struct {
	Code int
}

func (e ShellExitError) Error() string {
	return fmt.Sprintf("command exited %d", e.Code)
}

type SessionLaunchInfo struct {
	ContextCap    int
	ApprovalRoute launchcontract.ApprovalRoute
	CrewBound     bool
	AwarenessDirs []string
	Unprompted    bool
}

type SessionEvidence struct {
	TurnOpen, ToolOpen, Compacting bool
	TurnEnded                      bool
	ObservedCompletion             int64
	TerminalClaimsWorking          bool
	FollowsServer                  bool
}

type HostTerminals interface {
	Live(ctx context.Context) map[TerminalID]struct{}
	LocalLive(ctx context.Context) map[TerminalID]struct{}
	Start(ctx context.Context, spec TerminalSpec) error
	RequireStartable(ctx context.Context) error
	Adopt(ctx context.Context, t TerminalID)
	Owned(t TerminalID) bool
	Info(ctx context.Context, t TerminalID) (TerminalInfo, bool, error)
	Kill(ctx context.Context, t TerminalID, sig syscall.Signal) error
	Remove(ctx context.Context, t TerminalID) error
	RemoveExited(ctx context.Context, t TerminalID, exited Exited) error
}

type TerminalInfo struct {
	Running    bool
	PID        int
	Cols       uint16
	Rows       uint16
	Executable string
}

type TerminalSpec struct {
	ID         TerminalID
	Agent      string
	Label      string
	Dir        string
	Executable string
	Argv       []string
	Env        []string
}

type HostNotifications interface {
	List() ([]Notification, error)
	Ensure(n Notification) error
	Resolve(id string) error
}

type Notification struct {
	ID         string
	Kind       string
	Severity   string
	Title      string
	Body       string
	Trigger    string
	Impact     string
	Actions    []NotificationAction
	SourceKind string
	SourceID   string
}

type NotificationAction struct {
	Kind  string
	Label string
}

type HostApprovalRules interface {
	InScope(s SessionID) ([]protocol.ApprovalRule, error)
	Keep(ctx context.Context, s SessionID, scope protocol.ApprovalRuleScope, tool string, patterns []string) ([]protocol.ApprovalRule, error)
}

type HostProfiles interface {
	List() ([]string, error)
	Resolve(caller SessionID, requested string) (id, name string, err error)
}

type ProfileSnapshot struct {
	Fact     string
	Snapshot string
	Initial  func(profile string, msg *protocol.InitialStateMessage)
	Changed  func(profile string) any
}

type ServerRecords interface {
	TerminalViews(kind string) ([]TerminalView, error)
	SaveTerminalView(v TerminalView) error
	DeleteTerminalView(t TerminalID) error
}

type TerminalView struct {
	Terminal TerminalID
	Kind     string
	Profile  string
}

type FileConversations interface {
	Page(ctx context.Context, ref ConversationRef, opts transcript.PageOptions) (transcript.EventPage, error)
	LastReply(ctx context.Context, ref ConversationRef, max int) (string, error)
	Window(ctx context.Context, ref ConversationRef) (AssistantWindow, bool)
	Activity(ctx context.Context, ref ConversationRef, kind, cursor string) (protocol.TranscriptActivityResult, error)
	Path(ref ConversationRef) string
	Check(refs []ConversationRef, resumable func(id string) bool) map[ConversationRef]Availability
	Ready(ref ConversationRef, resumable func(id string) bool) bool
}
