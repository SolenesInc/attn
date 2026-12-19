package claudesdk

import (
	"encoding/json"
	"fmt"
)

type RewindFilesRequest struct {
	UserMessageID string    `json:"user_message_id"`
	DryRun        Opt[bool] `json:"dry_run,omitzero"`
}

func (RewindFilesRequest) Subtype() string { return "rewind_files" }

// RewindFilesOptions is the second argument of rewindFiles.
type RewindFilesOptions struct {
	DryRun Opt[bool] `json:"dryRun,omitzero"`
}

// RewindFilesResult is the CLI's answer to rewind_files as it wrote it.
type RewindFilesResult = json.RawMessage

func callRewindFiles(s *State, ref string, args []json.RawMessage, to Effects) error {
	var req RewindFilesRequest
	if len(args) == 0 {
		return fmt.Errorf("claudesdk: rewindFiles takes the user message id")
	}
	if err := json.Unmarshal(args[0], &req.UserMessageID); err != nil {
		return fmt.Errorf("claudesdk: rewindFiles: the user message id: %w", err)
	}
	if len(args) > 1 {
		var options RewindFilesOptions
		if err := json.Unmarshal(args[1], &options); err != nil {
			return fmt.Errorf("claudesdk: rewindFiles: the options: %w", err)
		}
		req.DryRun = options.DryRun
	}
	s.call(Call{Ref: ref, Request: req}, to)
	return nil
}

func resultRewindFiles(response json.RawMessage) (json.RawMessage, error) { return response, nil }
