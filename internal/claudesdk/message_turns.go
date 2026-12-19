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

// SystemInit is a view over the system/init frame that opens each turn (SDKSystemMessage). Raw is the whole line.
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

// Assistant is a view over an assistant frame (SDKAssistantMessage): one completed content block of a reply in
// Message. Raw is the whole line.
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

// User is a view over a user frame the CLI writes, such as a tool result (SDKUserMessage), or a user message it
// echoes back (SDKUserMessageReplay, IsReplay). Raw is the whole line.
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

// PartialAssistant is a view over a stream_event frame (SDKPartialAssistantMessage): one streaming event of the reply
// being generated, written only with includePartialMessages. Raw is the whole line.
type PartialAssistant struct {
	Raw              json.RawMessage `json:"-"`
	UUID             string          `json:"uuid"`
	SessionID        string          `json:"session_id"`
	ParentToolUseID  *string         `json:"parent_tool_use_id"`
	Event            json.RawMessage `json:"event"`
	UserMessageUUID  string          `json:"user_message_uuid"`
	UserMessageUUIDs []string        `json:"user_message_uuids"`
}

// LocalCommandOutput is a view over the output of a local slash command (SDKLocalCommandOutputMessage). Raw is the
// whole line.
type LocalCommandOutput struct {
	Raw       json.RawMessage `json:"-"`
	UUID      string          `json:"uuid"`
	SessionID string          `json:"session_id"`
	Content   string          `json:"content"`
}

// Result is a view over the result frame that ends each turn, success or error (SDKResultSuccess, SDKResultError).
// TotalCostUSD and ModelUsage are the query's totals so far, not the turn's. Raw is the whole line.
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

// TerminalReason is why a turn ended, on its result. An aborted_ reason, not the result's subtype, tells a turn the
// caller stopped (turns/priority-now-during-tool).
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

// view decodes m into V when m is of V's kind. A frame has a kind only when it is a JSON object, and a field the
// frame lacks or holds in another shape stays zero.
func view[V any](m Message, ofKind bool) (V, bool) {
	var v V
	if !ofKind {
		return v, false
	}
	_ = json.Unmarshal(m.Raw, &v)
	return v, true
}
