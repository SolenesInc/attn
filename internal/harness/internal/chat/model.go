package chat

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"math"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
)

func fromModel(head chatlog.Head) *chatlog.Model {
	switch {
	case head.Desired.Harness != "":
		model, effort := head.Desired.Model, head.Desired.Effort
		if head.Applied.Harness == head.Desired.Harness {
			if model == "" {
				model = head.Applied.Model
			}
			if effort == "" {
				effort = head.Applied.Effort
			}
		}
		return &chatlog.Model{Harness: string(head.Desired.Harness), ID: model, Effort: effort}
	case head.Applied.Harness != "":
		return &chatlog.Model{Harness: string(head.Applied.Harness), ID: head.Applied.Model, Effort: head.Applied.Effort}
	default:
		return nil
	}
}

func (c *Chat) namesCommand(ctx context.Context, text string) (bool, error) {
	name, slash := strings.CutPrefix(text, "/")
	if !slash {
		return false, nil
	}
	name, _, _ = strings.Cut(strings.Join(strings.Fields(name), " "), " ")
	commands, err := CommandsOf(ctx, c.log, string(c.h.def.ID()))
	return slices.ContainsFunc(commands, func(cmd chatlog.SlashCommand) bool { return cmd.Name == name }), err
}

func CommandsOf(ctx context.Context, log *chatlog.Chat, harnessID string) ([]chatlog.SlashCommand, error) {
	marks, err := log.Marks(ctx, math.MaxInt64)
	if err != nil {
		return nil, err
	}
	active := string(marks.Desired.Harness)
	if active == "" {
		active = string(marks.Applied.Harness)
	}
	if active != "" && harnessID != "" && active != harnessID {
		return nil, nil
	}
	var (
		owner   string
		current []chatlog.SlashCommand
	)
	for _, e := range marks.Entries {
		n, ok := e.Data.(chatlog.Notice)
		if !ok || n.Event != chatlog.NoticeCommands || n.Commands == nil {
			continue
		}
		if active != "" && n.Commands.Harness != "" && n.Commands.Harness != active {
			continue
		}
		owner, current = n.Commands.Harness, n.Commands.Items
	}
	if owner != "" && harnessID != "" && owner != harnessID {
		return nil, nil
	}
	return current, nil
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
	if model == "" {
		switch {
		case head.Desired.Harness == h.def.ID():
			model = head.Desired.Model
		case head.Applied.Harness == h.def.ID() && head.Applied.Model != "":
			model = head.Applied.Model
		default:
			model = current
		}
	}
	if !stays && head.Desired.Harness == h.def.ID() && head.Desired.Model == model && head.Desired.Effort == effort {
		return model, nil
	}
	shows := c.Shows()
	next := chatlog.Desired{
		Harness:             h.def.ID(),
		Model:               model,
		Effort:              effort,
		InstructionsVersion: c.InstructionsVersion(shows),
		ToolsHash:           c.toolsHash(shows),
		PermissionMode:      head.Desired.PermissionMode,
		Shows:               shows,
	}
	pick, err := pickID("model")
	if err != nil {
		return "", err
	}
	picked := chatlog.Model{Harness: string(h.def.ID()), ID: model, Effort: effort}
	who := h.person()
	asked := chatlog.Notice{Event: chatlog.NoticeModel, Author: &who, Model: &picked, At: c.Now()}
	if from := fromModel(head); from != nil && from.Harness != string(h.def.ID()) {
		asked.Text = switched(who.Name, from, picked)
	}
	if _, err := c.log.Commit(ctx, chatlog.Batch{
		Entries: []chatlog.Change{chatlog.Add{ID: pick, Data: asked}},
		Desired: &next,
		Stays:   stays,
	}); err != nil {
		return "", err
	}
	c.clearStartRefusal()
	c.syncCompactTimer(ctx)
	return model, nil
}

func pickID(kind string) (string, error) {
	b := make([]byte, 8)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return kind + "/" + hex.EncodeToString(b), nil
}

func (h *Harness) initDesired(ctx context.Context, c *Chat, req harness.LaunchRequest) error {
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	if head.Desired.Harness != "" {
		_, err = c.syncDesired(ctx)
		return err
	}
	shows := c.Shows()
	desired := chatlog.Desired{
		Harness:             h.def.ID(),
		Model:               req.Options.Model,
		Effort:              req.Options.Effort,
		InstructionsVersion: c.InstructionsVersion(shows),
		ToolsHash:           c.toolsHash(shows),
		Shows:               shows,
	}
	_, err = c.log.Commit(ctx, chatlog.Batch{Desired: &desired})
	return err
}
