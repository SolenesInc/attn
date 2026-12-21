package chat

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"math"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

func ModelOf(ctx context.Context, log *chatlog.Chat) (*chatlog.Model, error) {
	marks, err := log.Marks(ctx, math.MaxInt64)
	if err != nil {
		return nil, err
	}
	var newest *chatlog.Model
	for _, e := range marks.Entries {
		if n, ok := e.Data.(chatlog.Notice); ok && n.Model != nil {
			newest = newest.Then(*n.Model)
		}
	}
	return newest, nil
}

func (h *Harness) Model(ctx context.Context, s harness.SessionID, model, effort string) (string, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return "", err
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return "", err
	}
	stays := c.leavesFor(head) != nil
	if stays && head.Harness != h.def.ID() {
		return "", switching(s, *head.LeavingFor)
	}
	if head.Harness != h.def.ID() {
		if err := c.claim(ctx); err != nil {
			return "", err
		}
		if head, err = c.log.Head(ctx); err != nil {
			return "", err
		}
		if head.Harness != h.def.ID() {
			return "", c.notHeld(head)
		}
	}
	current, offered := h.mapper(c).Offered(head.AgentConfig)
	if model != "" && offered != nil && !slices.Contains(offered, model) {
		return "", fmt.Errorf("%s offers no model %q", h.def.Harness.DisplayName, model)
	}
	now, err := ModelOf(ctx, c.log)
	if err != nil {
		return "", err
	}
	if model == "" {
		if now != nil && now.Harness == h.def.ID() {
			model = now.ID
		} else {
			model = current
		}
	}
	picked := chatlog.Model{Harness: h.def.ID(), ID: model, Effort: effort, Asked: true}
	if !stays && now != nil && *now == picked {
		return model, nil
	}
	pick, err := pickID()
	if err != nil {
		return "", err
	}
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Author: ptr(author(harness.VoiceUser)), Model: &picked, At: c.Now()}
	if now != nil && now.Harness != h.def.ID() {
		asked.Text = switched(now, picked)
	}
	if _, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: pick, Data: asked}}, Stays: stays}); err != nil {
		return "", err
	}
	c.syncCompactTimer(ctx)
	return model, nil
}

func pickID() (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return "model/" + hex.EncodeToString(b), nil
}

func (h *Harness) askLaunchModel(ctx context.Context, c *Chat, req harness.LaunchRequest) error {
	current, err := ModelOf(ctx, c.log)
	if err != nil || current != nil {
		return err
	}
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Model: &chatlog.Model{Harness: h.def.ID(), ID: req.Options.Model, Effort: req.Options.Effort, Asked: true}}
	_, err = c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: "model/launch/" + req.Lifecycle, Data: asked}}})
	return err
}
