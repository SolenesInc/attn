package claudesdk

import (
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strconv"
)

// Event is something that happened to a query: a line from the CLI, its exit, or what the caller did. At is the
// time it happened, in nanoseconds on the driver's clock.
type Event interface{ when() int64 }

type Line struct {
	At   int64
	Text []byte
}

type Exited struct {
	At     int64
	Code   Opt[int]
	Signal string
	Stderr string
}

type Send struct {
	At      int64
	Message UserMessage
}

// Call sends an outbound control request; Ref is the caller's name for it, which the Resolve that answers it repeats.
type Call struct {
	At      int64
	Ref     string
	Request Request
}

// Answer is a callback's answer to the Ask named ID: Result is what the callback returned, as the TypeScript
// callback's return value in JSON, nil for undefined; Err is an error it threw.
type Answer struct {
	At     int64
	ID     string
	Result json.RawMessage
	Err    string
}

type EndInput struct {
	At           int64
	StringPrompt bool
}

type Tick struct{ At int64 }

// Close is close(), or a break out of the message loop.
type Close struct{ At int64 }

// Abort is the abort controller firing, or the prompt stream throwing.
type Abort struct{ At int64 }

func (e Line) when() int64     { return e.At }
func (e Exited) when() int64   { return e.At }
func (e Send) when() int64     { return e.At }
func (e Call) when() int64     { return e.At }
func (e Answer) when() int64   { return e.At }
func (e EndInput) when() int64 { return e.At }
func (e Tick) when() int64     { return e.At }
func (e Close) when() int64    { return e.At }
func (e Abort) when() int64    { return e.At }

// Request is an outbound control request; its JSON is the request body without its subtype.
type Request interface{ Subtype() string }

// InboundRequest is a control request from the CLI that a caller's callback answers.
type InboundRequest interface {
	Subtype() string
	// Callback names the Options callback that answers it, by its TypeScript name, and Input is what that callback
	// receives, as the TypeScript callback's arguments in one JSON object.
	Callback() string
	Input() json.RawMessage
	// Response turns the callback's answer into the control_response body the SDK writes.
	Response(answer json.RawMessage) (json.RawMessage, error)
}

// InitializeRef is the Ref of the Resolve that answers the initialize request Begin writes.
const InitializeRef = "initialize"

var errNotBegun = errors.New("claudesdk: the state was not made by Begin")

// ErrNotPorted is what a family's stub returns until the family ports it.
var ErrNotPorted = errors.New("claudesdk: not ported yet")

// Begin starts a query on a prepared CLI: it writes the initialize request, the first line any CLI receives.
func Begin(l Launch, b Beginning, to Effects) State {
	s := State{d: stateData{Schema: StateSchema, Begun: true, Seed: b.Seed, Startup: b.Startup, StringPrompt: b.StringPrompt}}
	s.d.Lifecycle = newLifecycle(l, b)
	s.d.Interrupt.Start = b.At
	s.d.Turns.Verbatim = l.options.VerbatimPrompts.Or(false)
	s.d.Hooks.CallbackIDs = slices.Sorted(maps.Keys(HookCallbacks(l.options)))
	s.d.Mcp = newMcpState(&l.options)
	s.d.WaitsForIdle = l.options.CanUseTool != nil || len(s.d.Hooks.CallbackIDs) > 0 || len(s.d.Mcp.SdkServers) > 0 || s.d.Mcp.Elicits || s.d.Mcp.Dialogs
	s.d.Frames.Ceiling, s.d.Frames.NoCeiling = runCeiling(l.Env)
	id := s.mint()
	s.d.Calls = append(s.d.Calls, pendingCall{ID: id, Ref: InitializeRef})
	s.d.Control.Request = l.initialize
	_, settings := initSettings(&l.options)
	s.d.Settings.SentSettings = settings
	s.d.Hooks.Block = hooksBlock(&l.options)
	s.d.Control.Holds = s.d.Mcp.SentServers || settings || s.d.Hooks.Block
	s.write(to, controlRequest(id, l.initialize))
	s.touch()
	return s
}

type Beginning struct {
	At                int64
	Seed              uint64
	Startup           bool
	StringPrompt      bool
	InitializeTimeout Opt[int64]
}

// Step applies one event and returns the next State. It does no I/O, reads no clock and draws no random number.
func Step(s State, ev Event, to Effects) State {
	if !s.d.Begun {
		to.Refused(Refused{Err: errNotBegun})
		return s
	}
	if s.d.Ended {
		return s
	}
	s.expire(ev.when(), to)
	s.expireStartup(ev.when(), to)
	s.writeInterrupt(ev, to)
	switch ev := ev.(type) {
	case Line:
		s.line(ev, to)
	case Exited:
		s.spareExited(to)
		s.exited(ev, to)
	case Send:
		s.send(ev, to)
	case Call:
		s.call(ev, to)
		s.rejectAfterClose(to)
	case Answer:
		s.answer(ev, to)
		s.mayCloseInput(to)
	case EndInput:
		s.d.StringPrompt = s.d.StringPrompt || ev.StringPrompt
		s.endInput(to)
	case Tick:
	case Close:
		s.close(to)
	case Abort:
		s.abort(to)
	case Claim:
		s.claim(ev, to)
	}
	return s
}

func (s *State) line(ev Line, to Effects) {
	m, shape := readFrame(ev.Text)
	switch shape {
	case frameSkipped:
		return
	case frameScalar:
		s.refuse(&TypeError{}, false, nil, to)
		return
	}
	s.observeStartup(m, ev.At)
	if row, ok := stdoutKinds[m.Kind()]; ok {
		row.on(s, m, to)
	} else {
		s.yield(m, to)
	}
	s.moveCeiling(m, ev.At)
}

func (s *State) yield(m Message, to Effects) {
	if s.d.Errors.ResultError && m.Type != "result" && m.Kind() != "system/session_state_changed" {
		s.d.Errors.ResultError, s.d.Errors.StartupFailureReason = false, ""
		s.touch()
	}
	if s.d.Lifecycle.Closing {
		return
	}
	to.Yield(Yield{Message: m})
}

func (s *State) write(to Effects, line []byte) {
	if s.d.InputClosed {
		return
	}
	to.Write(Write{Line: line})
}

func (s *State) closeInput(to Effects) {
	if s.d.InputClosed {
		return
	}
	s.d.InputClosed = true
	s.touch()
	to.CloseInput()
}

func (s *State) mint() string {
	s.d.Minted++
	return requestID(s.d.Seed, s.d.Minted)
}

// requestID is the n-th request id of a process: eleven base-36 digits drawn from the seed, as the SDK's ids look.
func requestID(seed, n uint64) string {
	x := seed + n*0x9E3779B97F4A7C15
	x = (x ^ (x >> 30)) * 0xBF58476D1CE4E5B9
	x = (x ^ (x >> 27)) * 0x94D049BB133111EB
	x ^= x >> 31
	id := strconv.FormatUint(x, 36)
	if len(id) > 11 {
		id = id[:11]
	}
	return id
}

func controlRequest(id string, request json.RawMessage) []byte {
	line, _ := json.Marshal(ControlRequestFrame{RequestID: id, Type: "control_request", Request: request})
	return line
}

func (s *State) call(ev Call, to Effects) {
	body, err := requestBody(ev.Request)
	if err != nil {
		to.Resolve(Resolve{Ref: ev.Ref, Err: err})
		return
	}
	id := s.mint()
	s.d.Calls = append(s.d.Calls, pendingCall{ID: id, Ref: ev.Ref})
	s.touch()
	if s.d.Control.Holds && !s.d.Control.Answered {
		s.d.Held = append(s.d.Held, controlRequest(id, body))
		return
	}
	s.write(to, controlRequest(id, body))
}

func requestBody(r Request) (json.RawMessage, error) {
	fields, err := json.Marshal(r)
	if err != nil {
		return nil, err
	}
	var body Record[json.RawMessage]
	if err := json.Unmarshal(fields, &body); err != nil {
		return nil, fmt.Errorf("claudesdk: a %s request encodes as an object: %w", r.Subtype(), err)
	}
	subtype, _ := json.Marshal(r.Subtype())
	body = append(Record[json.RawMessage]{{Key: "subtype", Value: subtype}}, body...)
	return json.Marshal(body)
}

// ControlError is the CLI's refusal of an outbound request.
type ControlError struct{ Message, Code string }

func (e *ControlError) Error() string { return "claudesdk: the CLI refused the request: " + e.Message }

func (e *ControlError) Kind() ErrorKind {
	return ErrorKind{Name: "Error", Fields: Record[any]{{Key: "errorClass", Value: "control_request_failed"}}}
}

// matchResponse resolves the outbound request a control_response answers; a response to no pending request is
// dropped.
func (s *State) matchResponse(m Message, to Effects) {
	var frame ControlResponseFrame
	var r ControlResponse
	if json.Unmarshal(m.Raw, &frame) != nil || json.Unmarshal(frame.Response, &r) != nil {
		return
	}
	for i, c := range s.d.Calls {
		if c.ID != r.RequestID {
			continue
		}
		s.d.Calls = append(s.d.Calls[:i:i], s.d.Calls[i+1:]...)
		s.touch()
		res := Resolve{Ref: c.Ref, Value: r.Response}
		if r.Subtype == "error" {
			var refused ControlErrorResponse
			_ = json.Unmarshal(frame.Response, &refused)
			res = Resolve{Ref: c.Ref, Err: &ControlError{Message: refused.Error, Code: refused.Code}}
		}
		if isClaimRef(c.Ref) {
			s.claimAnswered(c.Ref, res, to)
			return
		}
		if c.Ref == InitializeRef {
			res = s.initialized(res, to)
		}
		to.Resolve(res)
		if c.Redeliver && r.Subtype == "success" {
			s.redeliver(frame.Response, to)
		}
		return
	}
}

func (s *State) inbound(m Message, to Effects) {
	var frame ControlRequestFrame
	if json.Unmarshal(m.Raw, &frame) != nil || s.asking(frame.RequestID) || s.d.Lifecycle.Closing {
		return
	}
	subtype := jsonString(subtypeOf(frame.Request))
	row, ok := inboundRequests[subtype]
	if !ok {
		s.write(to, controlError(frame.RequestID, "Unsupported control request subtype: "+subtype, "unsupported_request"))
		return
	}
	req, err := row.decode(frame.RequestID, frame.Request)
	switch {
	case errors.Is(err, ErrNotPorted):
		s.unsupported(frame.RequestID, frame.Request, to)
	case err != nil:
		s.write(to, controlError(frame.RequestID, err.Error(), ""))
	default:
		s.ask(frame.RequestID, frame.Request, req, to)
	}
}

type answeredAlone interface {
	answerAlone(s *State) (Answer, bool)
}

func subtypeOf(request json.RawMessage) json.RawMessage {
	var r struct {
		Subtype json.RawMessage `json:"subtype"`
	}
	_ = json.Unmarshal(request, &r)
	return r.Subtype
}

// unsupported is what the SDK writes for an inbound subtype it does not handle.
func (s *State) unsupported(id string, request json.RawMessage, to Effects) {
	s.write(to, controlError(id, "Unsupported control request subtype: "+jsonString(subtypeOf(request)), "unsupported_request"))
}

func controlError(id, message, code string) []byte {
	return controlResponse(ControlErrorResponse{Subtype: "error", RequestID: id, Error: message, Code: code})
}

// isEmptyAnswer is a callback that returned null or undefined: the SDK answers a hook with it and any other callback
// with nothing (hooks/null-answer, hooks/undefined-answer, mcp/elicitation-null-answer, permissions/null-answer-then-interrupt).
func isEmptyAnswer(result json.RawMessage) bool { return result == nil || string(result) == "null" }

func controlSuccess(id string, response json.RawMessage) []byte {
	return controlResponse(ControlResponse{Subtype: "success", RequestID: id, Response: response})
}

func controlResponse(body any) []byte {
	raw, _ := json.Marshal(body)
	line, _ := json.Marshal(ControlResponseFrame{Type: "control_response", Response: raw})
	return line
}

// ask hands an inbound request to the caller's callback and remembers it until its Answer.
func (s *State) ask(id string, raw json.RawMessage, req InboundRequest, to Effects) {
	s.d.Asks = append(s.d.Asks, pendingAsk{ID: id, Request: raw})
	s.touch()
	if alone, ok := req.(answeredAlone); ok {
		if a, ok := alone.answerAlone(s); ok {
			a.ID = id
			s.answer(a, to)
			return
		}
	}
	to.Ask(Ask{ID: id, Request: req})
}

func (s *State) answer(ev Answer, to Effects) {
	for i, a := range s.d.Asks {
		if a.ID != ev.ID {
			continue
		}
		s.d.Asks = append(s.d.Asks[:i:i], s.d.Asks[i+1:]...)
		s.touch()
		if ev.Err != "" {
			s.write(to, controlError(a.ID, ev.Err, ""))
			return
		}
		row := inboundRequests[jsonString(subtypeOf(a.Request))]
		req, err := row.decode(a.ID, a.Request)
		if err != nil {
			s.write(to, controlError(a.ID, err.Error(), ""))
			return
		}
		if _, hook := req.(HookCallbackRequest); !hook && isEmptyAnswer(ev.Result) {
			return
		}
		body, err := req.Response(ev.Result)
		if err != nil {
			s.write(to, controlError(a.ID, err.Error(), ""))
			return
		}
		s.write(to, controlSuccess(a.ID, body))
		return
	}
}

// stdoutRow handles one kind of stdout frame, named by its manifest row. A kind no row names reaches the caller
// unchanged.
type stdoutRow struct {
	kind   string
	row    string
	family string
	on     func(*State, Message, Effects)
}

var stdoutTable = []stdoutRow{
	{"active_goal", "wire.stdout:active_goal", "kinds", onActiveGoal},
	{"assistant", "wire.stdout:assistant", "turns", onAssistant},
	{"auth_status", "wire.stdout:auth_status", "errors", onAuthStatus},
	{"control_cancel_request", "wire.stdout:control_cancel_request", "lifecycle", onControlCancelRequest},
	{"control_request", "wire.stdout:control_request", "frames", onControlRequest},
	{"control_response", "wire.stdout:control_response", "frames", onControlResponse},
	{"conversation_reset", "wire.stdout:conversation_reset", "kinds", onConversationReset},
	{"keep_alive", "wire.stdout:keep_alive", "frames", onKeepAlive},
	{"prompt_suggestion", "wire.stdout:prompt_suggestion", "kinds", onPromptSuggestion},
	{"rate_limit_event", "wire.stdout:rate_limit_event", "errors", onRateLimitEvent},
	{"result/error_during_execution", "wire.stdout:result/error_during_execution", "turns", onResultErrorDuringExecution},
	{"result/error_max_budget_usd", "wire.stdout:result/error_max_budget_usd", "turns", onResultErrorMaxBudgetUsd},
	{"result/error_max_structured_output_retries", "wire.stdout:result/error_max_structured_output_retries", "turns", onResultErrorMaxStructuredOutputRetries},
	{"result/error_max_turns", "wire.stdout:result/error_max_turns", "turns", onResultErrorMaxTurns},
	{"result/success", "wire.stdout:result/success", "turns", onResultSuccess},
	{"stream_event", "wire.stdout:stream_event", "turns", onStreamEvent},
	{"system/api_retry", "wire.stdout:system/api_retry", "errors", onSystemApiRetry},
	{"system/background_tasks_changed", "wire.stdout:system/background_tasks_changed", "background", onSystemBackgroundTasksChanged},
	{"system/commands_changed", "wire.stdout:system/commands_changed", "control", onSystemCommandsChanged},
	{"system/compact_boundary", "wire.stdout:system/compact_boundary", "context", onSystemCompactBoundary},
	{"system/control_request_progress", "wire.stdout:system/control_request_progress", "kinds", onSystemControlRequestProgress},
	{"system/elicitation_complete", "wire.stdout:system/elicitation_complete", "mcp", onSystemElicitationComplete},
	{"system/files_persisted", "wire.stdout:system/files_persisted", "kinds", onSystemFilesPersisted},
	{"system/hook_progress", "wire.stdout:system/hook_progress", "hooks", onSystemHookProgress},
	{"system/hook_response", "wire.stdout:system/hook_response", "hooks", onSystemHookResponse},
	{"system/hook_started", "wire.stdout:system/hook_started", "hooks", onSystemHookStarted},
	{"system/informational", "wire.stdout:system/informational", "kinds", onSystemInformational},
	{"system/init", "wire.stdout:system/init", "turns", onSystemInit},
	{"system/local_command_output", "wire.stdout:system/local_command_output", "turns", onSystemLocalCommandOutput},
	{"system/memory_recall", "wire.stdout:system/memory_recall", "kinds", onSystemMemoryRecall},
	{"system/mirror_error", "wire.stdout:system/mirror_error", "kinds", onSystemMirrorError},
	{"system/model_refusal_fallback", "wire.stdout:system/model_refusal_fallback", "errors", onSystemModelRefusalFallback},
	{"system/model_refusal_no_fallback", "wire.stdout:system/model_refusal_no_fallback", "errors", onSystemModelRefusalNoFallback},
	{"system/notification", "wire.stdout:system/notification", "kinds", onSystemNotification},
	{"system/permission_denied", "wire.stdout:system/permission_denied", "permissions", onSystemPermissionDenied},
	{"system/plugin_install", "wire.stdout:system/plugin_install", "settings", onSystemPluginInstall},
	{"system/session_state_changed", "wire.stdout:system/session_state_changed", "frames", onSystemSessionStateChanged},
	{"system/session_writes_lost", "wire.stdout:system/session_writes_lost", "errors", onSystemSessionWritesLost},
	{"system/status", "wire.stdout:system/status", "context", onSystemStatus},
	{"system/task_notification", "wire.stdout:system/task_notification", "background", onSystemTaskNotification},
	{"system/task_progress", "wire.stdout:system/task_progress", "background", onSystemTaskProgress},
	{"system/task_started", "wire.stdout:system/task_started", "background", onSystemTaskStarted},
	{"system/task_updated", "wire.stdout:system/task_updated", "background", onSystemTaskUpdated},
	{"system/thinking_tokens", "wire.stdout:system/thinking_tokens", "kinds", onSystemThinkingTokens},
	{"system/worker_shutting_down", "wire.stdout:system/worker_shutting_down", "kinds", onSystemWorkerShuttingDown},
	{"tool_progress", "wire.stdout:tool_progress", "kinds", onToolProgress},
	{"tool_use_summary", "wire.stdout:tool_use_summary", "kinds", onToolUseSummary},
	{"user", "wire.stdout:user", "turns", onUser},
	{"command_lifecycle", "capture.stdout:command_lifecycle", "turns", onCommandLifecycle},
	{"system/model_fallback", "capture.stdout:system/model_fallback", "errors", onSystemModelFallback},
	{"system/session_title_changed", "capture.stdout:system/session_title_changed", "sessions", onSystemSessionTitleChanged},
	{"system/ui_invalidate", "capture.stdout:system/ui_invalidate", "kinds", onSystemUiInvalidate},
	{"transcript_mirror", "capture.stdout:transcript_mirror", "frames", onTranscriptMirror},
}

var stdoutKinds = indexBy(stdoutTable, func(r stdoutRow) string { return r.kind })

// inboundRow reads a control request the CLI sends into the InboundRequest the caller answers. A subtype no row
// names, or one its family has not ported, gets the SDK's unsupported_request error.
type inboundRow struct {
	subtype string
	row     string
	family  string
	decode  func(id string, request json.RawMessage) (InboundRequest, error)
}

var inboundTable = []inboundRow{
	{"can_use_tool", "wire.control_request:can_use_tool", "permissions", decodeCanUseTool},
	{"hook_callback", "wire.control_request:hook_callback", "hooks", decodeHookCallback},
	{"elicitation", "wire.control_request:elicitation", "mcp", decodeElicitation},
	{"mcp_message", "wire.control_request:mcp_message", "mcp", decodeMcpMessage},
	{"request_user_dialog", "wire.control_request:request_user_dialog", "mcp", decodeRequestUserDialog},
	{"cancel_async_message", "wire.control_request:cancel_async_message", "control", decodeInternalOnly},
	{"file_suggestions", "wire.control_request:file_suggestions", "control", decodeInternalOnly},
	{"get_binary_version", "wire.control_request:get_binary_version", "control", decodeInternalOnly},
	{"get_hooks_listing", "wire.control_request:get_hooks_listing", "control", decodeInternalOnly},
	{"get_session_cost", "wire.control_request:get_session_cost", "control", decodeInternalOnly},
	{"get_task_output", "wire.control_request:get_task_output", "control", decodeInternalOnly},
	{"list_models", "wire.control_request:list_models", "control", decodeInternalOnly},
	{"list_permission_rules", "wire.control_request:list_permission_rules", "control", decodeInternalOnly},
	{"mcp_call", "wire.control_request:mcp_call", "control", decodeInternalOnly},
	{"register_repo_root", "wire.control_request:register_repo_root", "control", decodeInternalOnly},
	{"rename_session", "wire.control_request:rename_session", "control", decodeInternalOnly},
	{"set_color", "wire.control_request:set_color", "control", decodeInternalOnly},
	{"set_has_subscribers", "wire.control_request:set_has_subscribers", "control", decodeInternalOnly},
}

var inboundRequests = indexBy(inboundTable, func(r inboundRow) string { return r.subtype })

// outboundRow is a control request the SDK sends, with the Request type its family declares.
type outboundRow struct {
	subtype string
	row     string
	family  string
	request Request
}

var outboundTable = []outboundRow{
	{"apply_flag_settings", "wire.control_request:apply_flag_settings", "settings", ApplyFlagSettingsRequest{}},
	{"background_tasks", "wire.control_request:background_tasks", "background", BackgroundTasksRequest{}},
	{"get_context_usage", "wire.control_request:get_context_usage", "context", GetContextUsageRequest{}},
	{"get_settings", "wire.control_request:get_settings", "control", GetSettingsRequest{}},
	{"get_usage", "wire.control_request:get_usage", "control", GetUsageRequest{}},
	{"interrupt", "wire.control_request:interrupt", "interrupt", InterruptRequest{}},
	{"mcp_read_resource", "wire.control_request:mcp_read_resource", "mcp", McpReadResourceRequest{}},
	{"mcp_reconnect", "wire.control_request:mcp_reconnect", "mcp", McpReconnectRequest{}},
	{"mcp_set_servers", "wire.control_request:mcp_set_servers", "mcp", McpSetServersRequest{}},
	{"mcp_status", "wire.control_request:mcp_status", "mcp", McpStatusRequest{}},
	{"mcp_toggle", "wire.control_request:mcp_toggle", "mcp", McpToggleRequest{}},
	{"read_file", "wire.control_request:read_file", "control", ReadFileRequest{}},
	{"reload_output_styles", "wire.control_request:reload_output_styles", "settings", ReloadOutputStylesRequest{}},
	{"reload_plugins", "wire.control_request:reload_plugins", "settings", ReloadPluginsRequest{}},
	{"reload_skills", "wire.control_request:reload_skills", "settings", ReloadSkillsRequest{}},
	{"rewind_files", "wire.control_request:rewind_files", "sessions", RewindFilesRequest{}},
	{"seed_read_state", "wire.control_request:seed_read_state", "control", SeedReadStateRequest{}},
	{"set_max_thinking_tokens", "wire.control_request:set_max_thinking_tokens", "control", SetMaxThinkingTokensRequest{}},
	{"set_model", "wire.control_request:set_model", "control", SetModelRequest{}},
	{"set_permission_mode", "wire.control_request:set_permission_mode", "permissions", SetPermissionModeRequest{}},
	{"stop_task", "wire.control_request:stop_task", "interrupt", StopTaskRequest{}},
	{"update_settings", "wire.control_request:update_settings", "settings", UpdateSettingsRequest{}},
	{"set_mcp_permission_mode_override", "capture.control_request:set_mcp_permission_mode_override", "mcp", SetMcpPermissionModeOverrideRequest{}},
	{"claim_session", "capture.control_request:claim_session", "lifecycle", ClaimSessionRequest{}},
}

// MethodRow is one public Query method, by its TypeScript name: Call starts it on the core with the caller's
// arguments as JSON, and Result turns the Resolve that answers its Ref into what the method returns.
type MethodRow struct {
	Method string
	Row    string
	Family string
	Call   func(s *State, ref string, args []json.RawMessage, to Effects) error
	Result func(response json.RawMessage) (json.RawMessage, error)
}

var methodTable = []MethodRow{
	{"accountInfo", "member:Query.accountInfo", "control", callAccountInfo, resultAccountInfo},
	{"applyFlagSettings", "member:Query.applyFlagSettings", "settings", callApplyFlagSettings, resultApplyFlagSettings},
	{"backgroundTasks", "member:Query.backgroundTasks", "background", callBackgroundTasks, resultBackgroundTasks},
	{"close", "member:Query.close", "lifecycle", callClose, resultClose},
	{"getContextUsage", "member:Query.getContextUsage", "context", callGetContextUsage, resultGetContextUsage},
	{"initializationResult", "member:Query.initializationResult", "control", callInitializationResult, resultInitializationResult},
	{"interrupt", "member:Query.interrupt", "interrupt", callInterrupt, resultInterrupt},
	{"mcpServerStatus", "member:Query.mcpServerStatus", "mcp", callMcpServerStatus, resultMcpServerStatus},
	{"readFile", "member:Query.readFile", "control", callReadFile, resultReadFile},
	{"readMcpResource", "member:Query.readMcpResource", "mcp", callReadMcpResource, resultReadMcpResource},
	{"reconnectMcpServer", "member:Query.reconnectMcpServer", "mcp", callReconnectMcpServer, resultReconnectMcpServer},
	{"reinitialize", "member:Query.reinitialize", "control", callReinitialize, resultReinitialize},
	{"reloadOutputStyles", "member:Query.reloadOutputStyles", "settings", callReloadOutputStyles, resultReloadOutputStyles},
	{"reloadPlugins", "member:Query.reloadPlugins", "settings", callReloadPlugins, resultReloadPlugins},
	{"reloadSkills", "member:Query.reloadSkills", "settings", callReloadSkills, resultReloadSkills},
	{"rewindFiles", "member:Query.rewindFiles", "sessions", callRewindFiles, resultRewindFiles},
	{"seedReadState", "member:Query.seedReadState", "control", callSeedReadState, resultSeedReadState},
	{"setMaxThinkingTokens", "member:Query.setMaxThinkingTokens", "control", callSetMaxThinkingTokens, resultSetMaxThinkingTokens},
	{"setMcpPermissionModeOverride", "member:Query.setMcpPermissionModeOverride", "mcp", callSetMcpPermissionModeOverride, resultSetMcpPermissionModeOverride},
	{"setMcpServers", "member:Query.setMcpServers", "mcp", callSetMcpServers, resultSetMcpServers},
	{"setModel", "member:Query.setModel", "control", callSetModel, resultSetModel},
	{"setPermissionMode", "member:Query.setPermissionMode", "permissions", callSetPermissionMode, resultSetPermissionMode},
	{"stopTask", "member:Query.stopTask", "interrupt", callStopTask, resultStopTask},
	{"streamInput", "member:Query.streamInput", "turns", callStreamInput, resultStreamInput},
	{"supportedAgents", "member:Query.supportedAgents", "control", callSupportedAgents, resultSupportedAgents},
	{"supportedCommands", "member:Query.supportedCommands", "control", callSupportedCommands, resultSupportedCommands},
	{"supportedModels", "member:Query.supportedModels", "control", callSupportedModels, resultSupportedModels},
	{"toggleMcpServer", "member:Query.toggleMcpServer", "mcp", callToggleMcpServer, resultToggleMcpServer},
	{"updateSettings", "member:Query.updateSettings", "settings", callUpdateSettings, resultUpdateSettings},
	{"usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET", "member:Query.usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET", "control", callUsageExperimental, resultUsageExperimental},
}

// Method finds a Query method by its TypeScript name.
func Method(name string) (MethodRow, bool) {
	for _, m := range methodTable {
		if m.Method == name {
			return m, true
		}
	}
	return MethodRow{}, false
}

// CallMethod starts a Query method on the core, as Step does for an event.
func CallMethod(s State, m MethodRow, ref string, args []json.RawMessage, to Effects) (State, error) {
	if !s.d.Begun {
		return s, errNotBegun
	}
	err := m.Call(&s, ref, args, to)
	s.rejectAfterClose(to)
	return s, err
}

func indexBy[R any](rows []R, key func(R) string) map[string]R {
	index := make(map[string]R, len(rows))
	for _, r := range rows {
		index[key(r)] = r
	}
	return index
}
