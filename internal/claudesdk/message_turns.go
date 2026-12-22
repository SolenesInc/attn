package claudesdk

import "encoding/json"

func onAssistant(s *State, m Message, to Effects) { s.yield(m, to) }

func onResultErrorDuringExecution(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultErrorMaxBudgetUsd(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultErrorMaxStructuredOutputRetries(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultErrorMaxTurns(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultSuccess(s *State, m Message, to Effects) { s.resulted(m, to) }

func onStreamEvent(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemInit(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemLocalCommandOutput(s *State, m Message, to Effects) { s.yield(m, to) }

func onUser(s *State, m Message, to Effects) { s.yield(m, to) }

func onCommandLifecycle(s *State, m Message, to Effects) { s.yield(m, to) }

// CommandLifecycle says what became of a message sent with a uuid: queued, started, then completed or cancelled.
type CommandLifecycle struct {
	CommandUUID string       `json:"command_uuid"`
	State       CommandState `json:"state"`
}

type CommandState string

const (
	CommandQueued    CommandState = "queued"
	CommandStarted   CommandState = "started"
	CommandCompleted CommandState = "completed"
	CommandCancelled CommandState = "cancelled"
)

type SystemInit struct {
	Raw               json.RawMessage `json:"-"`
	UUID              string          `json:"uuid"`
	SessionID         string          `json:"session_id"`
	ClaudeCodeVersion string          `json:"claude_code_version"`
	Cwd               string          `json:"cwd"`
	Model             string          `json:"model"`
	PermissionMode    string          `json:"permissionMode"`
	Tools             []string        `json:"tools"`
}

type Assistant struct {
	Raw              json.RawMessage `json:"-"`
	UUID             string          `json:"uuid"`
	SessionID        string          `json:"session_id"`
	ParentToolUseID  *string         `json:"parent_tool_use_id"`
	Message          json.RawMessage `json:"message"`
	Error            string          `json:"error"`
	UserMessageUUID  string          `json:"user_message_uuid"`
	UserMessageUUIDs []string        `json:"user_message_uuids"`
}

type User struct {
	Raw             json.RawMessage `json:"-"`
	UUID            string          `json:"uuid"`
	SessionID       string          `json:"session_id"`
	ParentToolUseID *string         `json:"parent_tool_use_id"`
	Message         json.RawMessage `json:"message"`
	ToolUseResult   json.RawMessage `json:"tool_use_result"`
	IsSynthetic     bool            `json:"isSynthetic"`
	IsReplay        bool            `json:"isReplay"`
}

type PartialAssistant struct {
	Raw              json.RawMessage `json:"-"`
	UUID             string          `json:"uuid"`
	SessionID        string          `json:"session_id"`
	ParentToolUseID  *string         `json:"parent_tool_use_id"`
	Event            json.RawMessage `json:"event"`
	UserMessageUUID  string          `json:"user_message_uuid"`
	UserMessageUUIDs []string        `json:"user_message_uuids"`
}

type LocalCommandOutput struct {
	Raw       json.RawMessage `json:"-"`
	UUID      string          `json:"uuid"`
	SessionID string          `json:"session_id"`
	Content   string          `json:"content"`
}

type Result struct {
	Raw               json.RawMessage `json:"-"`
	Subtype           string          `json:"subtype"`
	UUID              string          `json:"uuid"`
	SessionID         string          `json:"session_id"`
	IsError           bool            `json:"is_error"`
	NumTurns          int             `json:"num_turns"`
	Result            string          `json:"result"`
	StopReason        *string         `json:"stop_reason"`
	TerminalReason    TerminalReason  `json:"terminal_reason"`
	Errors            []string        `json:"errors"`
	TotalCostUSD      float64         `json:"total_cost_usd"`
	Usage             json.RawMessage `json:"usage"`
	ModelUsage        json.RawMessage `json:"modelUsage"`
	PermissionDenials json.RawMessage `json:"permission_denials"`
	StructuredOutput  json.RawMessage `json:"structured_output"`
	UserMessageUUID   string          `json:"user_message_uuid"`
	UserMessageUUIDs  []string        `json:"user_message_uuids"`
}

type TerminalReason string

const (
	TerminalBlockingLimit                  TerminalReason = "blocking_limit"
	TerminalRapidRefillBreaker             TerminalReason = "rapid_refill_breaker"
	TerminalPromptTooLong                  TerminalReason = "prompt_too_long"
	TerminalImageError                     TerminalReason = "image_error"
	TerminalModelError                     TerminalReason = "model_error"
	TerminalAPIError                       TerminalReason = "api_error"
	TerminalMalformedToolUseExhausted      TerminalReason = "malformed_tool_use_exhausted"
	TerminalAbortedStreaming               TerminalReason = "aborted_streaming"
	TerminalAbortedTools                   TerminalReason = "aborted_tools"
	TerminalStopHookPrevented              TerminalReason = "stop_hook_prevented"
	TerminalHookStopped                    TerminalReason = "hook_stopped"
	TerminalToolDeferred                   TerminalReason = "tool_deferred"
	TerminalMaxTurns                       TerminalReason = "max_turns"
	TerminalBackgroundRequested            TerminalReason = "background_requested"
	TerminalConversationEnded              TerminalReason = "conversation_ended"
	TerminalCompleted                      TerminalReason = "completed"
	TerminalBudgetExhausted                TerminalReason = "budget_exhausted"
	TerminalFiveHourLineReached            TerminalReason = "five_hour_line_reached"
	TerminalStructuredOutputRetryExhausted TerminalReason = "structured_output_retry_exhausted"
	TerminalToolDeferredUnavailable        TerminalReason = "tool_deferred_unavailable"
	TerminalTurnSetupFailed                TerminalReason = "turn_setup_failed"
)

func (m Message) CommandLifecycle() (CommandLifecycle, bool) {
	return view[CommandLifecycle](m, m.Type == "command_lifecycle")
}

func (m Message) SystemInit() (SystemInit, bool) {
	v, ok := view[SystemInit](m, m.Kind() == "system/init")
	v.Raw = m.Raw
	return v, ok
}

func (m Message) Assistant() (Assistant, bool) {
	v, ok := view[Assistant](m, m.Type == "assistant")
	v.Raw = m.Raw
	return v, ok
}

func (m Message) User() (User, bool) {
	v, ok := view[User](m, m.Type == "user")
	v.Raw = m.Raw
	return v, ok
}

func (m Message) PartialAssistant() (PartialAssistant, bool) {
	v, ok := view[PartialAssistant](m, m.Type == "stream_event")
	v.Raw = m.Raw
	return v, ok
}

func (m Message) LocalCommandOutput() (LocalCommandOutput, bool) {
	v, ok := view[LocalCommandOutput](m, m.Kind() == "system/local_command_output")
	v.Raw = m.Raw
	return v, ok
}

func (m Message) Result() (Result, bool) {
	v, ok := view[Result](m, m.Type == "result")
	v.Raw = m.Raw
	return v, ok
}

func view[V any](m Message, ofKind bool) (V, bool) {
	var v V
	if !ofKind {
		return v, false
	}
	_ = json.Unmarshal(m.Raw, &v)
	return v, true
}
