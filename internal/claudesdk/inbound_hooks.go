package claudesdk

import (
	"encoding/json"
	"fmt"
	"slices"
)

type hooksState struct {
	CallbackIDs []string `json:"callback_ids,omitzero"`
	Block       bool     `json:"block,omitzero"`
}

type HookCallbackRequest struct {
	CallbackID string
	HookInput  HookInput
	ToolUseID  Opt[string]
}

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

func (HookCallbackRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	return answer, nil
}

func (HookCallbackRequest) answersEmpty() {}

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

type UnknownHookCallbackError struct{ CallbackID string }

func (e *UnknownHookCallbackError) Error() string {
	return "No hook callback found for ID: " + e.CallbackID
}
