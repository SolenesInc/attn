package claudesdk

import (
	"encoding/json"
	"fmt"
)

// GetSettingsRequest asks the CLI for its effective settings; no TypeScript method sends it (attn's Query.Settings).
type GetSettingsRequest struct{}

func (GetSettingsRequest) Subtype() string { return "get_settings" }

type GetUsageRequest struct {
	SkipBehaviors Opt[bool] `json:"skip_behaviors,omitzero"`
}

func (GetUsageRequest) Subtype() string { return "get_usage" }

type ReadFileRequest struct {
	Path     string      `json:"path"`
	MaxBytes Opt[int64]  `json:"max_bytes,omitzero"`
	Encoding Opt[string] `json:"encoding,omitzero"`
}

func (ReadFileRequest) Subtype() string { return "read_file" }

type SeedReadStateRequest struct {
	Path  string `json:"path"`
	Mtime int64  `json:"mtime"`
}

func (SeedReadStateRequest) Subtype() string { return "seed_read_state" }

type SetMaxThinkingTokensRequest struct {
	MaxThinkingTokens Null[int64]  `json:"max_thinking_tokens,omitzero"`
	ThinkingDisplay   Null[string] `json:"thinking_display,omitzero"`
}

func (SetMaxThinkingTokensRequest) Subtype() string { return "set_max_thinking_tokens" }

type SetModelRequest struct {
	Model Opt[string] `json:"model,omitzero"`
}

func (SetModelRequest) Subtype() string { return "set_model" }

// ReadFileOptions are readFile's options: Encoding is "utf-8" or "base64".
type ReadFileOptions struct {
	MaxBytes Opt[int64]  `json:"maxBytes,omitzero"`
	Encoding Opt[string] `json:"encoding,omitzero"`
}

// UsageOptions are usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET's options.
type UsageOptions struct {
	SkipBehaviors Opt[bool] `json:"skipBehaviors,omitzero"`
}

// AccountInfo, SlashCommand, ModelInfo, AgentInfo, UsageReport and ReadFileResponse are parts of the CLI's answers,
// as the CLI wrote them.
type (
	AccountInfo      struct{ Raw json.RawMessage }
	SlashCommand     struct{ Raw json.RawMessage }
	ModelInfo        struct{ Raw json.RawMessage }
	AgentInfo        struct{ Raw json.RawMessage }
	UsageReport      struct{ Raw json.RawMessage }
	ReadFileResponse struct{ Raw json.RawMessage }
)

func (v AccountInfo) MarshalJSON() ([]byte, error)       { return marshalRaw(v.Raw) }
func (v *AccountInfo) UnmarshalJSON(b []byte) error      { return unmarshalRaw(&v.Raw, b) }
func (v SlashCommand) MarshalJSON() ([]byte, error)      { return marshalRaw(v.Raw) }
func (v *SlashCommand) UnmarshalJSON(b []byte) error     { return unmarshalRaw(&v.Raw, b) }
func (v ModelInfo) MarshalJSON() ([]byte, error)         { return marshalRaw(v.Raw) }
func (v *ModelInfo) UnmarshalJSON(b []byte) error        { return unmarshalRaw(&v.Raw, b) }
func (v AgentInfo) MarshalJSON() ([]byte, error)         { return marshalRaw(v.Raw) }
func (v *AgentInfo) UnmarshalJSON(b []byte) error        { return unmarshalRaw(&v.Raw, b) }
func (v UsageReport) MarshalJSON() ([]byte, error)       { return marshalRaw(v.Raw) }
func (v *UsageReport) UnmarshalJSON(b []byte) error      { return unmarshalRaw(&v.Raw, b) }
func (v ReadFileResponse) MarshalJSON() ([]byte, error)  { return marshalRaw(v.Raw) }
func (v *ReadFileResponse) UnmarshalJSON(b []byte) error { return unmarshalRaw(&v.Raw, b) }

// AppliedSettings is the applied part of the CLI's get_settings answer: the model and effort in force, and the rest
// as the CLI wrote it.
type AppliedSettings struct {
	Model  string
	Effort string
	Raw    json.RawMessage
}

// ReadAppliedSettings reads the applied settings out of the CLI's answer to a GetSettingsRequest.
func ReadAppliedSettings(response json.RawMessage) (AppliedSettings, error) {
	var answer struct {
		Applied json.RawMessage `json:"applied"`
	}
	if err := json.Unmarshal(response, &answer); err != nil {
		return AppliedSettings{}, fmt.Errorf("claudesdk: read the get_settings answer: %w", err)
	}
	var applied struct {
		Model  *string `json:"model"`
		Effort *string `json:"effort"`
	}
	if err := json.Unmarshal(answer.Applied, &applied); err != nil {
		return AppliedSettings{}, fmt.Errorf("claudesdk: read the get_settings answer's applied settings: %w", err)
	}
	s := AppliedSettings{Raw: answer.Applied}
	if applied.Model != nil {
		s.Model = *applied.Model
	}
	if applied.Effort != nil {
		s.Effort = *applied.Effort
	}
	return s, nil
}

// args decodes a method's JSON arguments into into, in order; an argument the caller left out keeps its zero value.
func args(method string, raw []json.RawMessage, into ...any) error {
	if len(raw) > len(into) {
		return fmt.Errorf("claudesdk: %s takes %d arguments, got %d", method, len(into), len(raw))
	}
	for i, a := range raw {
		if err := json.Unmarshal(a, into[i]); err != nil {
			return fmt.Errorf("claudesdk: argument %d of %s: %w", i+1, method, err)
		}
	}
	return nil
}

// answerPart is one top-level field of the CLI's answer, nil when the answer lacks it.
func answerPart(object json.RawMessage, name string) (json.RawMessage, error) {
	var fields Record[json.RawMessage]
	if err := json.Unmarshal(object, &fields); err != nil {
		return nil, err
	}
	v, _ := fields.Get(name)
	return v, nil
}

func callAccountInfo(s *State, ref string, raw []json.RawMessage, to Effects) error {
	if err := args("accountInfo", raw); err != nil {
		return err
	}
	s.readAnswer(ref, to)
	return nil
}

func resultAccountInfo(response json.RawMessage) (json.RawMessage, error) {
	return answerPart(response, "account")
}

func callInitializationResult(s *State, ref string, raw []json.RawMessage, to Effects) error {
	if err := args("initializationResult", raw); err != nil {
		return err
	}
	s.readAnswer(ref, to)
	return nil
}

func resultInitializationResult(response json.RawMessage) (json.RawMessage, error) {
	return response, nil
}

func callReadFile(s *State, ref string, raw []json.RawMessage, to Effects) error {
	var req ReadFileRequest
	var opts ReadFileOptions
	if err := args("readFile", raw, &req.Path, &opts); err != nil {
		return err
	}
	req.MaxBytes, req.Encoding = opts.MaxBytes, opts.Encoding
	s.call(Call{Ref: ref, Request: req}, to)
	return nil
}

func resultReadFile(response json.RawMessage) (json.RawMessage, error) { return response, nil }

// callReinitialize sends the initialize request again as Begin wrote it; the CLI's answer leaves the first one, which
// initializationResult reads, in place. An ask its answer lists that the caller never got is delivered then
// (control/reinitialize-redelivers-unseen-ask).
func callReinitialize(s *State, ref string, raw []json.RawMessage, to Effects) error {
	if err := args("reinitialize", raw); err != nil {
		return err
	}
	id := s.mint()
	s.d.Calls = append(s.d.Calls, pendingCall{ID: id, Ref: ref, Redeliver: true})
	s.touch()
	s.write(to, controlRequest(id, s.d.Control.Request))
	return nil
}

func resultReinitialize(response json.RawMessage) (json.RawMessage, error) { return response, nil }

// redeliver asks the caller every request a reinitialize answer lists in pending_permission_requests that is not
// pending already; one
// still pending keeps its first callback, whose answer settles it (control/reinitialize-pending-ask).
func (s *State) redeliver(frame json.RawMessage, to Effects) {
	var r struct {
		Pending []json.RawMessage `json:"pending_permission_requests"`
	}
	_ = json.Unmarshal(frame, &r)
	for _, request := range r.Pending {
		s.inbound(Message{Raw: request}, to)
	}
}

func callSeedReadState(s *State, ref string, raw []json.RawMessage, to Effects) error {
	var req SeedReadStateRequest
	if err := args("seedReadState", raw, &req.Path, &req.Mtime); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: req}, to)
	return nil
}

func resultSeedReadState(response json.RawMessage) (json.RawMessage, error) { return nil, nil }

func callSetMaxThinkingTokens(s *State, ref string, raw []json.RawMessage, to Effects) error {
	var req SetMaxThinkingTokensRequest
	if err := args("setMaxThinkingTokens", raw, &req.MaxThinkingTokens, &req.ThinkingDisplay); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: req}, to)
	return nil
}

func resultSetMaxThinkingTokens(response json.RawMessage) (json.RawMessage, error) { return nil, nil }

func callSetModel(s *State, ref string, raw []json.RawMessage, to Effects) error {
	var req SetModelRequest
	if err := args("setModel", raw, &req.Model); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: req}, to)
	return nil
}

func resultSetModel(response json.RawMessage) (json.RawMessage, error) { return nil, nil }

func callSupportedAgents(s *State, ref string, raw []json.RawMessage, to Effects) error {
	if err := args("supportedAgents", raw); err != nil {
		return err
	}
	s.readAnswer(ref, to)
	return nil
}

func resultSupportedAgents(response json.RawMessage) (json.RawMessage, error) {
	return answerPart(response, "agents")
}

// callSupportedCommands answers with the newest command list: the one the last system/commands_changed pushed, else
// the initialize answer's.
func callSupportedCommands(s *State, ref string, raw []json.RawMessage, to Effects) error {
	if err := args("supportedCommands", raw); err != nil {
		return err
	}
	if s.d.Control.Commands != nil {
		pushed, _ := json.Marshal(Record[json.RawMessage]{{Key: "commands", Value: s.d.Control.Commands}})
		to.Resolve(Resolve{Ref: ref, Value: pushed})
		return nil
	}
	s.readAnswer(ref, to)
	return nil
}

func resultSupportedCommands(response json.RawMessage) (json.RawMessage, error) {
	return answerPart(response, "commands")
}

func callSupportedModels(s *State, ref string, raw []json.RawMessage, to Effects) error {
	if err := args("supportedModels", raw); err != nil {
		return err
	}
	s.readAnswer(ref, to)
	return nil
}

func resultSupportedModels(response json.RawMessage) (json.RawMessage, error) {
	return answerPart(response, "models")
}

func callUsageExperimental(s *State, ref string, raw []json.RawMessage, to Effects) error {
	var opts UsageOptions
	if err := args("usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET", raw, &opts); err != nil {
		return err
	}
	s.call(Call{Ref: ref, Request: GetUsageRequest(opts)}, to)
	return nil
}

func resultUsageExperimental(response json.RawMessage) (json.RawMessage, error) { return response, nil }

// decodeInternalOnly is an internal-only subtype (D6), which the SDK answers with unsupported_request when the CLI sends it.
func decodeInternalOnly(string, json.RawMessage) (InboundRequest, error) { return nil, ErrNotPorted }
