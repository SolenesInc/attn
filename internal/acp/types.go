package acp

import (
	"encoding/json"
	"fmt"
)

// ProtocolVersion is the ACP version attn speaks.
const ProtocolVersion = 1

// Methods of ACP version 1 that attn calls or answers.
const (
	MethodInitialize        = "initialize"
	MethodSessionNew        = "session/new"
	MethodSessionLoad       = "session/load"
	MethodSessionResume     = "session/resume"
	MethodSessionPrompt     = "session/prompt"
	MethodSessionCancel     = "session/cancel"
	MethodSetConfigOption   = "session/set_config_option"
	MethodSessionUpdate     = "session/update"
	MethodRequestPermission = "session/request_permission"
)

type InitializeParams struct {
	ProtocolVersion    int                `json:"protocolVersion"`
	ClientCapabilities ClientCapabilities `json:"clientCapabilities"`
	ClientInfo         *Implementation    `json:"clientInfo,omitempty"`
}

type ClientCapabilities struct {
	FS       FileSystemCapability `json:"fs"`
	Terminal bool                 `json:"terminal"`
	Auth     *AuthCapabilities    `json:"auth,omitempty"`
	Meta     *Meta                `json:"_meta,omitempty"`
}

// Meta is the vendor extensions attn declares or reads under _meta: JetBrains' AIR.
type Meta struct {
	JetBrains *JetBrains `json:"jetbrains,omitempty"`
}

type JetBrains struct {
	AIR *AIR `json:"air,omitempty"`
}

// AIR is JetBrains' AIR extension. A client declares it in initialize with its version and capabilities, and the agent
// confirms it in its answer; claude-agent-acp 0.115.1 then states each model option's ReasoningEfforts.
type AIR struct {
	Version          int               `json:"version"`
	Capabilities     []string          `json:"capabilities,omitzero"`
	ReasoningEfforts *ReasoningEfforts `json:"reasoningEfforts,omitempty"`
}

type ReasoningEfforts struct {
	Values []string `json:"values"`
}

// AIR is the AIR extension m carries, or nil.
func (m *Meta) AIR() *AIR {
	if m == nil || m.JetBrains == nil {
		return nil
	}
	return m.JetBrains.AIR
}

// AuthCapabilities: with Terminal, the client runs an agent's login in a terminal, so the agent lists its methods
// of type terminal.
type AuthCapabilities struct {
	Terminal bool `json:"terminal"`
}

type FileSystemCapability struct {
	ReadTextFile  bool `json:"readTextFile"`
	WriteTextFile bool `json:"writeTextFile"`
}

type Implementation struct {
	Name    string `json:"name"`
	Title   string `json:"title,omitempty"`
	Version string `json:"version"`
}

type InitializeResult struct {
	ProtocolVersion   int               `json:"protocolVersion"`
	AgentCapabilities AgentCapabilities `json:"agentCapabilities"`
	AgentInfo         *Implementation   `json:"agentInfo,omitempty"`
	AuthMethods       []AuthMethod      `json:"authMethods"`
	Meta              *Meta             `json:"_meta,omitempty"`
}

type AgentCapabilities struct {
	LoadSession         bool                `json:"loadSession"`
	PromptCapabilities  PromptCapabilities  `json:"promptCapabilities"`
	MCPCapabilities     MCPCapabilities     `json:"mcpCapabilities"`
	SessionCapabilities SessionCapabilities `json:"sessionCapabilities"`
}

type PromptCapabilities struct {
	Image           bool `json:"image"`
	Audio           bool `json:"audio"`
	EmbeddedContext bool `json:"embeddedContext"`
}

type MCPCapabilities struct {
	HTTP bool `json:"http"`
	SSE  bool `json:"sse"`
}

// SessionCapabilities: a capability is stated by its key being present.
type SessionCapabilities struct {
	Resume       *json.RawMessage `json:"resume,omitempty"`
	SystemPrompt *json.RawMessage `json:"systemPrompt,omitempty"`
}

type AuthMethod struct {
	ID          string            `json:"id"`
	Name        string            `json:"name"`
	Description string            `json:"description,omitempty"`
	Type        string            `json:"type,omitempty"`
	Args        []string          `json:"args,omitempty"`
	Env         map[string]string `json:"env,omitempty"`
}

// AuthTerminal is the type of an auth method the client runs as the agent's own command with the method's Args and
// Env, in a terminal the person types in.
const AuthTerminal = "terminal"

// MethodAuthStatusUpdate is the notification in which claude-agent-acp 0.115.1 and codex-acp 2.13.0 say, before
// they answer session/new, whether they are signed in, and as whom.
const MethodAuthStatusUpdate = "auth/status_update"

// Auth states of an auth/status_update.
const (
	AuthAuthenticated   = "authenticated"
	AuthUnauthenticated = "unauthenticated"
)

type AuthStatusUpdate struct {
	State    string        `json:"state"`
	Accounts []AuthAccount `json:"accounts,omitempty"`
}

type AuthAccount struct {
	Label       string `json:"label"`
	Active      bool   `json:"active"`
	Description string `json:"description,omitempty"`
}

type NewSessionParams struct {
	Cwd          string         `json:"cwd"`
	MCPServers   []MCPServer    `json:"mcpServers"`
	SystemPrompt *SystemPrompt  `json:"systemPrompt,omitempty"`
	Meta         map[string]any `json:"_meta,omitempty"`
}

// LoadSessionParams is also the params of session/resume.
type LoadSessionParams struct {
	SessionID    string         `json:"sessionId"`
	Cwd          string         `json:"cwd"`
	MCPServers   []MCPServer    `json:"mcpServers"`
	SystemPrompt *SystemPrompt  `json:"systemPrompt,omitempty"`
	Meta         map[string]any `json:"_meta,omitempty"`
}

type MCPServer struct {
	Type    string       `json:"type"`
	Name    string       `json:"name"`
	URL     string       `json:"url"`
	Headers []HTTPHeader `json:"headers"`
}

type HTTPHeader struct {
	Name  string `json:"name"`
	Value string `json:"value"`
}

const SystemPromptAppend = "append"

type SystemPrompt struct {
	Mode    string         `json:"mode"`
	Content []ContentBlock `json:"content"`
}

type NewSessionResult struct {
	SessionID     string         `json:"sessionId"`
	ConfigOptions []ConfigOption `json:"configOptions"`
	Models        *SessionModels `json:"models,omitempty"`
	Modes         *SessionModes  `json:"modes,omitempty"`
}

// LoadSessionResult is also the result of session/resume.
type LoadSessionResult struct {
	ConfigOptions []ConfigOption `json:"configOptions"`
	Modes         *SessionModes  `json:"modes,omitempty"`
}

type SessionModels struct {
	AvailableModels []ModelInfo `json:"availableModels"`
	CurrentModelID  string      `json:"currentModelId,omitempty"`
}

type ModelInfo struct {
	ModelID     string `json:"modelId"`
	Name        string `json:"name"`
	Description string `json:"description,omitempty"`
}

type SessionModes struct {
	CurrentModeID  string        `json:"currentModeId"`
	AvailableModes []SessionMode `json:"availableModes"`
}

type SessionMode struct {
	ID          string `json:"id"`
	Name        string `json:"name"`
	Description string `json:"description,omitempty"`
}

// CodeAuthRequired is the JSON-RPC error code of ACP's auth_required: the agent needs a sign-in first.
const CodeAuthRequired = -32000

// Config option categories attn reads.
const (
	CategoryModel        = "model"
	CategoryThoughtLevel = "thought_level"
)

type ConfigOption struct {
	ID           string              `json:"id"`
	Name         string              `json:"name"`
	Description  string              `json:"description,omitempty"`
	Category     string              `json:"category,omitempty"`
	Type         string              `json:"type"`
	CurrentValue json.RawMessage     `json:"currentValue"`
	Options      []ConfigOptionValue `json:"options,omitempty"`
}

type ConfigOptionValue struct {
	Value       string `json:"value"`
	Name        string `json:"name"`
	Description string `json:"description,omitempty"`
	Meta        *Meta  `json:"_meta,omitempty"`
}

type SetConfigOptionParams struct {
	SessionID string `json:"sessionId"`
	ConfigID  string `json:"configId"`
	Value     string `json:"value"`
}

type SetConfigOptionResult struct {
	ConfigOptions []ConfigOption `json:"configOptions"`
}

type PromptParams struct {
	SessionID string         `json:"sessionId"`
	Prompt    []ContentBlock `json:"prompt"`
}

// Stop reasons of a session/prompt reply.
const (
	StopEndTurn         = "end_turn"
	StopMaxTokens       = "max_tokens"
	StopMaxTurnRequests = "max_turn_requests"
	StopRefusal         = "refusal"
	StopCancelled       = "cancelled"
)

type PromptResult struct {
	StopReason string `json:"stopReason"`
	Usage      *Usage `json:"usage,omitempty"`
}

type Usage struct {
	InputTokens       int64 `json:"inputTokens"`
	OutputTokens      int64 `json:"outputTokens"`
	CachedReadTokens  int64 `json:"cachedReadTokens,omitempty"`
	CachedWriteTokens int64 `json:"cachedWriteTokens,omitempty"`
	ThoughtTokens     int64 `json:"thoughtTokens,omitempty"`
	TotalTokens       int64 `json:"totalTokens"`
}

type CancelParams struct {
	SessionID string `json:"sessionId"`
}

type ContentBlock struct {
	Type     string `json:"type"`
	Text     string `json:"text,omitempty"`
	MimeType string `json:"mimeType,omitempty"`
	Data     string `json:"data,omitempty"`
	URI      string `json:"uri,omitempty"`
}

func TextBlock(text string) ContentBlock { return ContentBlock{Type: "text", Text: text} }

type SessionNotification struct {
	SessionID string        `json:"sessionId"`
	Update    SessionUpdate `json:"update"`
}

// Kinds of session/update.
const (
	UpdateUserMessageChunk  = "user_message_chunk"
	UpdateAgentMessageChunk = "agent_message_chunk"
	UpdateAgentThoughtChunk = "agent_thought_chunk"
	UpdateToolCall          = "tool_call"
	UpdateToolCallUpdate    = "tool_call_update"
	UpdatePlan              = "plan"
	UpdateAvailableCommands = "available_commands_update"
	UpdateCurrentMode       = "current_mode_update"
	UpdateConfigOption      = "config_option_update"
	UpdateSessionInfo       = "session_info_update"
	UpdateUsage             = "usage_update"
)

// SessionUpdate holds one session/update as sent. Decode turns it into the type its kind names.
type SessionUpdate struct {
	Kind string
	raw  json.RawMessage
}

func (u *SessionUpdate) UnmarshalJSON(data []byte) error {
	var head struct {
		Kind string `json:"sessionUpdate"`
	}
	if err := json.Unmarshal(data, &head); err != nil {
		return err
	}
	u.Kind, u.raw = head.Kind, append(json.RawMessage(nil), data...)
	return nil
}

func (u SessionUpdate) MarshalJSON() ([]byte, error) { return u.raw, nil }

// Decode returns *ContentChunk, *ToolCall (for tool_call and tool_call_update), *Plan, *UsageUpdate,
// *SessionInfoUpdate, *ConfigOptionUpdate, *CurrentModeUpdate or *AvailableCommandsUpdate. It returns nil for a
// kind attn does not know.
func (u SessionUpdate) Decode() (any, error) {
	var v any
	switch u.Kind {
	case UpdateUserMessageChunk, UpdateAgentMessageChunk, UpdateAgentThoughtChunk:
		v = &ContentChunk{}
	case UpdateToolCall, UpdateToolCallUpdate:
		v = &ToolCall{}
	case UpdatePlan:
		v = &Plan{}
	case UpdateUsage:
		v = &UsageUpdate{}
	case UpdateSessionInfo:
		v = &SessionInfoUpdate{}
	case UpdateConfigOption:
		v = &ConfigOptionUpdate{}
	case UpdateCurrentMode:
		v = &CurrentModeUpdate{}
	case UpdateAvailableCommands:
		v = &AvailableCommandsUpdate{}
	default:
		return nil, nil
	}
	if err := json.Unmarshal(u.raw, v); err != nil {
		return nil, fmt.Errorf("acp: %s: %w", u.Kind, err)
	}
	return v, nil
}

// ContentChunk is a piece of a user's, the agent's or the agent's reasoning message. agy sends no MessageID.
type ContentChunk struct {
	Content   ContentBlock `json:"content"`
	MessageID string       `json:"messageId,omitempty"`
}

// Tool call kinds and statuses.
const (
	ToolRead    = "read"
	ToolEdit    = "edit"
	ToolDelete  = "delete"
	ToolMove    = "move"
	ToolSearch  = "search"
	ToolExecute = "execute"
	ToolThink   = "think"
	ToolFetch   = "fetch"
	ToolOther   = "other"

	ToolPending    = "pending"
	ToolInProgress = "in_progress"
	ToolCompleted  = "completed"
	ToolFailed     = "failed"
)

// ToolCall is a tool_call, or a tool_call_update that sets only the fields it sends.
type ToolCall struct {
	ToolCallID string            `json:"toolCallId"`
	Title      *string           `json:"title,omitempty"`
	Kind       *string           `json:"kind,omitempty"`
	Status     *string           `json:"status,omitempty"`
	RawInput   json.RawMessage   `json:"rawInput,omitempty"`
	RawOutput  json.RawMessage   `json:"rawOutput,omitempty"`
	Content    []ToolCallContent `json:"content,omitempty"`
	Locations  []ToolLocation    `json:"locations,omitempty"`
	Meta       json.RawMessage   `json:"_meta,omitempty"`
}

// BackgroundTask is the task a call left running when it returned, as Claude's tool_call_update names it in
// "_meta.claudeCode.toolResponse.backgroundTaskId", and empty for any other call.
func (t ToolCall) BackgroundTask() string {
	var meta struct {
		ClaudeCode struct {
			ToolResponse struct {
				BackgroundTaskID string `json:"backgroundTaskId"`
			} `json:"toolResponse"`
		} `json:"claudeCode"`
	}
	if json.Unmarshal(t.Meta, &meta) != nil {
		return ""
	}
	return meta.ClaudeCode.ToolResponse.BackgroundTaskID
}

type ToolCallContent struct {
	Type       string        `json:"type"`
	Content    *ContentBlock `json:"content,omitempty"`
	Path       string        `json:"path,omitempty"`
	OldText    *string       `json:"oldText,omitempty"`
	NewText    string        `json:"newText,omitempty"`
	TerminalID string        `json:"terminalId,omitempty"`
}

type ToolLocation struct {
	Path string `json:"path"`
	Line *int   `json:"line,omitempty"`
}

type Plan struct {
	Entries []PlanEntry `json:"entries"`
}

type PlanEntry struct {
	Content  string `json:"content"`
	Priority string `json:"priority"`
	Status   string `json:"status"`
}

// UsageUpdate: the context window used and its size. On Claude, the update that closes a turn, or work the agent
// started by itself, carries the cost of the conversation so far, across its turns and resumes, and an update amid
// one carries none (F20).
type UsageUpdate struct {
	Used int64           `json:"used"`
	Size int64           `json:"size"`
	Cost *Cost           `json:"cost,omitempty"`
	Meta json.RawMessage `json:"_meta,omitempty"`
}

// Model is the model that spent the usage, where the agent names it in Meta, else "".
func (u UsageUpdate) Model() string {
	var meta struct {
		Model string `json:"_claude/model"`
	}
	if json.Unmarshal(u.Meta, &meta) != nil {
		return ""
	}
	return meta.Model
}

type Cost struct {
	Amount   float64 `json:"amount"`
	Currency string  `json:"currency"`
}

type SessionInfoUpdate struct {
	Title     *string         `json:"title,omitempty"`
	UpdatedAt string          `json:"updatedAt,omitempty"`
	Meta      json.RawMessage `json:"_meta,omitempty"`
}

type ConfigOptionUpdate struct {
	ConfigOptions []ConfigOption `json:"configOptions"`
}

type CurrentModeUpdate struct {
	CurrentModeID string `json:"currentModeId"`
}

type AvailableCommandsUpdate struct {
	AvailableCommands []AvailableCommand `json:"availableCommands"`
}

type AvailableCommand struct {
	Name        string `json:"name"`
	Description string `json:"description"`
}

// Permission option kinds.
const (
	AllowOnce    = "allow_once"
	AllowAlways  = "allow_always"
	RejectOnce   = "reject_once"
	RejectAlways = "reject_always"
)

type RequestPermissionParams struct {
	SessionID string             `json:"sessionId"`
	ToolCall  ToolCall           `json:"toolCall"`
	Options   []PermissionOption `json:"options"`
}

type PermissionOption struct {
	OptionID string `json:"optionId"`
	Name     string `json:"name"`
	Kind     string `json:"kind"`
}

type RequestPermissionResult struct {
	Outcome PermissionOutcome `json:"outcome"`
}

// PermissionOutcome is "selected" with an OptionID, or "cancelled".
type PermissionOutcome struct {
	Outcome  string `json:"outcome"`
	OptionID string `json:"optionId,omitempty"`
}
