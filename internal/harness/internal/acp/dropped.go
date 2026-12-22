package acp

import (
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/chat"
)

func (h *handler) steersTheStopDropped(ctx context.Context) ([]chatlog.Input, error) {
	if !h.harness.def.StopDropsSteers {
		return nil, nil
	}
	page, err := h.c.Log().Page(ctx, 0, chat.PageSize)
	if err != nil {
		return nil, err
	}
	var words []chatlog.Input
	stopped := false
	for _, e := range slices.Backward(page.Entries) {
		switch d := e.Data.(type) {
		case chatlog.Notice:
		case chatlog.User:
			words = append([]chatlog.Input{{ID: d.Input, Text: d.Text, Pictures: d.Pictures}}, words...)
		case chatlog.Attn:
			words = append([]chatlog.Input{{ID: d.Input, Text: d.Text}}, words...)
		case chatlog.End:
			if stopped {
				return h.withoutTheRunsPrompt(ctx, words)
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
	return h.withoutTheRunsPrompt(ctx, words)
}

func (h *handler) withoutTheRunsPrompt(ctx context.Context, words []chatlog.Input) ([]chatlog.Input, error) {
	if len(words) == 0 {
		return nil, nil
	}
	carried, err := h.c.Log().CarriedBy(ctx, words[0].ID)
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(words[1:], func(in chatlog.Input) bool { return slices.Contains(carried, in.ID) }), nil
}
