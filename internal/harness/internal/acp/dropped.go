package acp

import (
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

func (h *handler) steersTheStopDropped(ctx context.Context) ([]chatlog.User, error) {
	if !h.harness.def.StopDropsSteers {
		return nil, nil
	}
	page, err := h.c.Log().Page(ctx, 0, chat.PageSize)
	if err != nil {
		return nil, err
	}
	var words []chatlog.User
	stopped := false
	for _, e := range slices.Backward(page.Entries) {
		switch d := e.Data.(type) {
		case chatlog.Notice:
		case chatlog.User:
			words = append([]chatlog.User{d}, words...)
		case chatlog.End:
			if stopped {
				return withoutTheRunsPrompt(words), nil
			}
			if d.Outcome != chatlog.Interrupted || d.Harness != string(h.harness.def.ID()) {
				return nil, nil
			}
			stopped = true
		default:
			if !stopped {
				return nil, nil
			}
		}
	}
	if len(page.Entries) == chat.PageSize {
		return words, nil
	}
	return withoutTheRunsPrompt(words), nil
}

func withoutTheRunsPrompt(words []chatlog.User) []chatlog.User { return words[min(1, len(words)):] }
