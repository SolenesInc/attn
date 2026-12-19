package claudesdk

import (
	"encoding/json"
	"fmt"
)

type kindsState struct{}

func onActiveGoal(s *State, m Message, to Effects) { s.yield(m, to) }

func onConversationReset(s *State, m Message, to Effects) { s.yield(m, to) }

func onPromptSuggestion(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemControlRequestProgress(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemFilesPersisted(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemInformational(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemMemoryRecall(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemMirrorError(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemNotification(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemThinkingTokens(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemWorkerShuttingDown(s *State, m Message, to Effects) { s.yield(m, to) }

func onToolProgress(s *State, m Message, to Effects) { s.yield(m, to) }

func onToolUseSummary(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemUiInvalidate(s *State, m Message, to Effects) { s.yield(m, to) }

// kindsView decodes m into a view of one kind. A field the view does not name stays in m.Raw.
func kindsView(m Message, kind string, view any) error {
	if m.Kind() != kind {
		return fmt.Errorf("claudesdk: a %q message is not %q", m.Kind(), kind)
	}
	if err := json.Unmarshal(m.Raw, view); err != nil {
		return fmt.Errorf("claudesdk: read %s: %w", kind, err)
	}
	return nil
}

// ActiveGoalMessage is SDKActiveGoalMessage: a /goal check found the goal met, which clears it (Value is null), or
// not met yet.
type ActiveGoalMessage struct {
	Value     Null[ActiveGoal] `json:"value"`
	UUID      string           `json:"uuid"`
	SessionID string           `json:"session_id"`
}

type ActiveGoal struct {
	Condition     string      `json:"condition"`
	Iterations    int64       `json:"iterations"`
	SetAt         int64       `json:"set_at"`
	TokensAtStart int64       `json:"tokens_at_start"`
	LastReason    Opt[string] `json:"last_reason,omitzero"`
}

func (m Message) ActiveGoal() (ActiveGoalMessage, error) {
	var v ActiveGoalMessage
	return v, kindsView(m, "active_goal", &v)
}

// ConversationResetMessage is SDKConversationResetMessage: the conversation was discarded, by /clear among others,
// and goes on under NewConversationID.
type ConversationResetMessage struct {
	NewConversationID string      `json:"new_conversation_id"`
	Trigger           Opt[string] `json:"trigger,omitzero"`
	UserMessageUUID   Opt[string] `json:"user_message_uuid,omitzero"`
	Timestamp         Opt[string] `json:"timestamp,omitzero"`
	UUID              string      `json:"uuid"`
	SessionID         string      `json:"session_id"`
}

func (m Message) ConversationReset() (ConversationResetMessage, error) {
	var v ConversationResetMessage
	return v, kindsView(m, "conversation_reset", &v)
}

// PromptSuggestionMessage is SDKPromptSuggestionMessage: a predicted next prompt, after a turn.
type PromptSuggestionMessage struct {
	Suggestion string `json:"suggestion"`
	UUID       string `json:"uuid"`
	SessionID  string `json:"session_id"`
}

func (m Message) PromptSuggestion() (PromptSuggestionMessage, error) {
	var v PromptSuggestionMessage
	return v, kindsView(m, "prompt_suggestion", &v)
}

// ControlRequestProgressMessage is SDKControlRequestProgressMessage: progress of a long control request the caller
// sent, named by RequestID. The retry counters come only with Status "api_retry".
type ControlRequestProgressMessage struct {
	RequestID    string      `json:"request_id"`
	Status       string      `json:"status"`
	Attempt      Opt[int64]  `json:"attempt,omitzero"`
	MaxRetries   Opt[int64]  `json:"max_retries,omitzero"`
	RetryDelayMs Opt[int64]  `json:"retry_delay_ms,omitzero"`
	ErrorStatus  Null[int64] `json:"error_status,omitzero"`
	UUID         string      `json:"uuid"`
	SessionID    string      `json:"session_id"`
}

func (m Message) ControlRequestProgress() (ControlRequestProgressMessage, error) {
	var v ControlRequestProgressMessage
	return v, kindsView(m, "system/control_request_progress", &v)
}

// FilesPersistedEvent is SDKFilesPersistedEvent: files the CLI uploaded, and those it failed to.
type FilesPersistedEvent struct {
	Files       []PersistedFile   `json:"files"`
	Failed      []UnpersistedFile `json:"failed"`
	ProcessedAt string            `json:"processed_at"`
	UUID        string            `json:"uuid"`
	SessionID   string            `json:"session_id"`
}

type PersistedFile struct {
	Filename string `json:"filename"`
	FileID   string `json:"file_id"`
}

type UnpersistedFile struct {
	Filename string `json:"filename"`
	Error    string `json:"error"`
}

func (m Message) FilesPersisted() (FilesPersistedEvent, error) {
	var v FilesPersistedEvent
	return v, kindsView(m, "system/files_persisted", &v)
}

// InformationalMessage is SDKInformationalMessage: a plain-text banner at a level, such as a hook's feedback or a
// warning. PreventContinuation says execution stops after it.
type InformationalMessage struct {
	Content             string      `json:"content"`
	Level               string      `json:"level"`
	ToolUseID           Opt[string] `json:"tool_use_id,omitzero"`
	PreventContinuation Opt[bool]   `json:"prevent_continuation,omitzero"`
	Tag                 Opt[string] `json:"tag,omitzero"`
	UUID                string      `json:"uuid"`
	SessionID           string      `json:"session_id"`
}

func (m Message) Informational() (InformationalMessage, error) {
	var v InformationalMessage
	return v, kindsView(m, "system/informational", &v)
}

// MemoryRecallMessage is SDKMemoryRecallMessage: memories the CLI brought into the turn.
type MemoryRecallMessage struct {
	Mode      string           `json:"mode"`
	Memories  []RecalledMemory `json:"memories"`
	UUID      string           `json:"uuid"`
	SessionID string           `json:"session_id"`
}

type RecalledMemory struct {
	Path    string      `json:"path"`
	Scope   string      `json:"scope"`
	Content Opt[string] `json:"content,omitzero"`
}

func (m Message) MemoryRecall() (MemoryRecallMessage, error) {
	var v MemoryRecallMessage
	return v, kindsView(m, "system/memory_recall", &v)
}

// MirrorErrorMessage is SDKMirrorErrorMessage: a batch of transcript lines a session store refused, now dropped.
type MirrorErrorMessage struct {
	Error     string         `json:"error"`
	Key       MirrorErrorKey `json:"key"`
	UUID      string         `json:"uuid"`
	SessionID string         `json:"session_id"`
}

type MirrorErrorKey struct {
	ProjectKey string      `json:"projectKey"`
	SessionID  string      `json:"sessionId"`
	Subpath    Opt[string] `json:"subpath,omitzero"`
}

func (m Message) MirrorError() (MirrorErrorMessage, error) {
	var v MirrorErrorMessage
	return v, kindsView(m, "system/mirror_error", &v)
}

// NotificationMessage is SDKNotificationMessage: a text notification with a key and a priority.
type NotificationMessage struct {
	Key       string      `json:"key"`
	Text      string      `json:"text"`
	Priority  string      `json:"priority"`
	Color     Opt[string] `json:"color,omitzero"`
	TimeoutMs Opt[int64]  `json:"timeout_ms,omitzero"`
	UUID      string      `json:"uuid"`
	SessionID string      `json:"session_id"`
}

func (m Message) Notification() (NotificationMessage, error) {
	var v NotificationMessage
	return v, kindsView(m, "system/notification", &v)
}

// ThinkingTokensMessage is SDKThinkingTokensMessage: an estimate of the thinking tokens so far in the current
// thinking block, for progress only.
type ThinkingTokensMessage struct {
	EstimatedTokens      int64       `json:"estimated_tokens"`
	EstimatedTokensDelta int64       `json:"estimated_tokens_delta"`
	UserMessageUUID      Opt[string] `json:"user_message_uuid,omitzero"`
	UUID                 string      `json:"uuid"`
	SessionID            string      `json:"session_id"`
}

func (m Message) ThinkingTokens() (ThinkingTokensMessage, error) {
	var v ThinkingTokensMessage
	return v, kindsView(m, "system/thinking_tokens", &v)
}

// WorkerShuttingDownMessage is SDKWorkerShuttingDownMessage: a remote worker's reason for going away.
type WorkerShuttingDownMessage struct {
	Reason    string `json:"reason"`
	UUID      string `json:"uuid"`
	SessionID string `json:"session_id"`
}

func (m Message) WorkerShuttingDown() (WorkerShuttingDownMessage, error) {
	var v WorkerShuttingDownMessage
	return v, kindsView(m, "system/worker_shutting_down", &v)
}

// ToolProgressMessage is SDKToolProgressMessage: a tool call, or a hook, still running after ElapsedTimeSeconds.
type ToolProgressMessage struct {
	ToolUseID          string                         `json:"tool_use_id"`
	ToolName           string                         `json:"tool_name"`
	ParentToolUseID    Null[string]                   `json:"parent_tool_use_id"`
	ElapsedTimeSeconds float64                        `json:"elapsed_time_seconds"`
	TaskID             Opt[string]                    `json:"task_id,omitzero"`
	Heartbeat          Opt[bool]                      `json:"heartbeat,omitzero"`
	SubagentType       Opt[string]                    `json:"subagent_type,omitzero"`
	SubagentRetry      Opt[ToolProgressSubagentRetry] `json:"subagent_retry,omitzero"`
	Description        Opt[string]                    `json:"description,omitzero"`
	UUID               string                         `json:"uuid"`
	SessionID          string                         `json:"session_id"`
}

// ToolProgressSubagentRetry is a subagent waiting out an API retry.
type ToolProgressSubagentRetry struct {
	AgentID       string      `json:"agent_id"`
	Attempt       int64       `json:"attempt"`
	MaxRetries    int64       `json:"max_retries"`
	RetryDelayMs  int64       `json:"retry_delay_ms"`
	ErrorStatus   Null[int64] `json:"error_status"`
	ErrorCategory string      `json:"error_category"`
}

func (m Message) ToolProgress() (ToolProgressMessage, error) {
	var v ToolProgressMessage
	return v, kindsView(m, "tool_progress", &v)
}

// ToolUseSummaryMessage is SDKToolUseSummaryMessage: a summary of the tool calls named by PrecedingToolUseIDs.
type ToolUseSummaryMessage struct {
	Summary             string   `json:"summary"`
	PrecedingToolUseIDs []string `json:"preceding_tool_use_ids"`
	UUID                string   `json:"uuid"`
	SessionID           string   `json:"session_id"`
}

func (m Message) ToolUseSummary() (ToolUseSummaryMessage, error) {
	var v ToolUseSummaryMessage
	return v, kindsView(m, "tool_use_summary", &v)
}

// SessionCronSummary is a scheduled wakeup of the session, as a Stop or SubagentStop hook's input lists it.
type SessionCronSummary struct {
	ID        string `json:"id"`
	Schedule  string `json:"schedule"`
	Recurring bool   `json:"recurring"`
	Prompt    string `json:"prompt"`
}
