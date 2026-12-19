package claudesdk

import "encoding/json"

type GetSettingsRequest struct{}

func (GetSettingsRequest) Subtype() string { return "get_settings" }

type GetUsageRequest struct{}

func (GetUsageRequest) Subtype() string { return "get_usage" }

type ReadFileRequest struct{}

func (ReadFileRequest) Subtype() string { return "read_file" }

type SeedReadStateRequest struct{}

func (SeedReadStateRequest) Subtype() string { return "seed_read_state" }

type SetMaxThinkingTokensRequest struct{}

func (SetMaxThinkingTokensRequest) Subtype() string { return "set_max_thinking_tokens" }

type SetModelRequest struct{}

func (SetModelRequest) Subtype() string { return "set_model" }

func callAccountInfo(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultAccountInfo(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callInitializationResult(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultInitializationResult(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callReadFile(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReadFile(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callReinitialize(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultReinitialize(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callSeedReadState(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSeedReadState(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callSetMaxThinkingTokens(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSetMaxThinkingTokens(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callSetModel(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSetModel(response json.RawMessage) (json.RawMessage, error) { return nil, ErrNotPorted }

func callSupportedAgents(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSupportedAgents(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callSupportedCommands(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSupportedCommands(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callSupportedModels(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultSupportedModels(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}

func callUsageExperimental(s *State, ref string, args []json.RawMessage, to Effects) error {
	return ErrNotPorted
}

func resultUsageExperimental(response json.RawMessage) (json.RawMessage, error) {
	return nil, ErrNotPorted
}
