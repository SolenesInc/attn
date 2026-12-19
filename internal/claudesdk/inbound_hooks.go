package claudesdk

import (
	"encoding/json"
	"fmt"
	"slices"
)

// hooksState holds the ids the initialize request announced, so a hook_callback for any other id is refused at once.
type hooksState struct {
	CallbackIDs []string `json:"callback_ids,omitzero"`
	// Block says a matcher group has onFailure: 'block', so the first user line waits for the initialize answer,
	// which must confirm the CLI applies it (hooks/on-failure-block).
	Block bool `json:"block,omitzero"`
}

// HookCallbackRequest is the CLI's hook_callback request: run the callback the initialize request announced as
// CallbackID with the hook's input.
type HookCallbackRequest struct {
	CallbackID string
	HookInput  HookInput
	ToolUseID  Opt[string]
}

// HookCall is the Input of a HookCallbackRequest: the callback's id beside the two arguments a HookCallback takes.
type HookCall struct {
	CallbackID string      `json:"callbackId"`
	Input      HookInput   `json:"input"`
	ToolUseID  Opt[string] `json:"toolUseID,omitzero"`
}

func (HookCallbackRequest) Subtype() string { return "hook_callback" }

func (HookCallbackRequest) Callback() string { return "hooks" }

func (r HookCallbackRequest) Input() json.RawMessage {
	b, err := json.Marshal(HookCall{CallbackID: r.CallbackID, Input: r.HookInput, ToolUseID: r.ToolUseID})
	if err != nil {
		panic("claudesdk: encode a hook call: " + err.Error())
	}
	return b
}

// Response is the callback's answer as it returned it.
func (HookCallbackRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return answer, nil
}

// answerAlone refuses a callback id the initialize request did not announce, as the SDK does before any callback runs.
func (r HookCallbackRequest) answerAlone(s *State) (Answer, bool) {
	if slices.Contains(s.d.Hooks.CallbackIDs, r.CallbackID) {
		return Answer{}, false
	}
	return Answer{Err: (&UnknownHookCallbackError{CallbackID: r.CallbackID}).Error()}, true
}

func decodeHookCallback(_ string, request json.RawMessage) (InboundRequest, error) {
	var r struct {
		CallbackID string      `json:"callback_id"`
		Input      HookInput   `json:"input"`
		ToolUseID  Opt[string] `json:"tool_use_id"`
	}
	if err := json.Unmarshal(request, &r); err != nil {
		return nil, fmt.Errorf("claudesdk: a hook_callback request: %w", err)
	}
	return HookCallbackRequest{CallbackID: r.CallbackID, HookInput: r.Input, ToolUseID: r.ToolUseID}, nil
}

// UnknownHookCallbackError answers a hook_callback whose callback id the initialize request did not announce.
type UnknownHookCallbackError struct{ CallbackID string }

func (e *UnknownHookCallbackError) Error() string {
	return "No hook callback found for ID: " + e.CallbackID
}
