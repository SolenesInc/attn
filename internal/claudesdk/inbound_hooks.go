package claudesdk

import (
	"encoding/json"
	"fmt"
)

type hooksState struct{}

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

func decodeHookCallback(request json.RawMessage) (InboundRequest, error) {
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
