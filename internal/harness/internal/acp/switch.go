package acp

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/pausepoint"
)

func (h *Harness) Leave(ctx context.Context, s harness.SessionID, to harness.Choice) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	if to.Harness == h.def.ID() {
		return fmt.Errorf("chat %s runs on %s already", s, h.def.Harness.DisplayName)
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	if waits := head.LeavingFor; to.Model == "" && waits != nil && waits.Harness == to.Harness {
		to.Model = waits.Model
	}
	switch {
	case head.Harness != "" && head.Harness != h.def.ID():
		return fmt.Errorf("%s holds chat %s, not %s", displayName(head.Harness), s, h.def.Harness.DisplayName)
	case head.LeavingFor != nil && *head.LeavingFor == to:
	case head.Harness == "" && head.LeavingFor != nil:
		return switching(s, *head.LeavingFor)
	default:
		from, err := chatModel(ctx, c.log)
		if err != nil {
			return err
		}
		id, err := pickID()
		if err != nil {
			return err
		}
		picked := chatlog.Model{Harness: to.Harness, ID: to.Model, Effort: to.Effort, Asked: true}
		notice := chatlog.Notice{Event: chatlog.NoticeModel, Author: new(author(harness.VoiceUser)), Text: switched(from, picked), Model: &picked, At: c.now()}
		if _, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: id, Data: notice}}, Leaving: &to}); err != nil {
			return err
		}
		crashpoint.At(pausepoint.ChatSwitchLeaving)
	}
	return c.start(ctx, "", nil)
}

func switching(s harness.SessionID, to harness.Choice) error {
	return fmt.Errorf("chat %s is switching to %s: pick again once it has", s, displayName(to.Harness))
}

// switched is the row that marks a switch from one harness and model to another.
func switched(from *chatlog.Model, to chatlog.Model) string {
	text := author(harness.VoiceUser).Name + " switched "
	if from != nil {
		text += "from " + modelName(*from) + " "
	}
	return text + "to " + modelName(to)
}

func modelName(m chatlog.Model) string {
	parts := []string{displayName(m.Harness)}
	for _, part := range []string{m.ID, m.Effort} {
		if part != "" {
			parts = append(parts, part)
		}
	}
	return strings.Join(parts, " · ")
}

func displayName(id harness.ID) string {
	for _, def := range acpdef.Definitions {
		if def.ID() == id {
			return def.Harness.DisplayName
		}
	}
	return string(id)
}

// leavesFor is the pick a switch away from this harness waits on, or nil when the chat stays on it or waits for it.
func (c *chat) leavesFor(head chatlog.Head) *harness.Choice {
	if to := head.LeavingFor; to != nil && to.Harness != c.h.def.ID() {
		return to
	}
	return nil
}

// claim takes the chat for this harness, and goes on leaving it when a switch away from this harness waits. Inputs the
// chat took meanwhile are sent.
func (c *chat) claim(ctx context.Context) error {
	stored, err := c.log.Stored(ctx)
	if err != nil {
		return err
	}
	if len(stored) > 0 {
		if err := c.serve(ctx); err != nil {
			return err
		}
		head, err := c.log.Head(ctx)
		if err != nil {
			return err
		}
		if head.Harness != c.h.def.ID() && c.leavesFor(head) == nil {
			return c.notHeld(head)
		}
		return nil
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.agent != nil {
		return nil
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	if c.leavesFor(head) != nil {
		return c.parkLocked(ctx)
	}
	held, err := c.holdLocked(ctx, head)
	if err != nil {
		return err
	}
	if !held {
		head, err := c.log.Head(ctx)
		if err != nil {
			return err
		}
		return c.notHeld(head)
	}
	return nil
}

func (c *chat) notHeld(head chatlog.Head) error {
	if head.Harness != "" && head.Harness != c.h.def.ID() {
		return fmt.Errorf("%s holds chat %s, not %s", displayName(head.Harness), c.id, c.h.def.Harness.DisplayName)
	}
	if to := c.leavesFor(head); to != nil {
		return switching(c.id, *to)
	}
	return fmt.Errorf("%s does not hold chat %s", c.h.def.Harness.DisplayName, c.id)
}

// holdLocked makes this harness the one that holds the chat, and stops an agent of another harness that held it,
// unless another harness took the chat from this one. It answers whether this harness holds the chat. The caller holds
// c.mu.
func (c *chat) holdLocked(ctx context.Context, head chatlog.Head) (bool, error) {
	if head.Harness == c.h.def.ID() {
		return true, nil
	}
	left, held, err := c.log.Hold(ctx, c.h.def.ID())
	if err != nil || !held {
		return false, err
	}
	if head.LeavingFor != nil {
		crashpoint.At(pausepoint.ChatSwitchHeld)
		pausepoint.At(pausepoint.ChatSwitchHeld)
	}
	c.endJournal(ctx, left.Host)
	return true, nil
}

// parkLocked parks this harness's session for the chat, which no agent of it runs, and reports Left. The caller holds
// c.mu.
func (c *chat) parkLocked(ctx context.Context) error {
	left, to, err := c.log.Park(ctx, c.h.def.ID())
	if err != nil || to == nil {
		return err
	}
	crashpoint.At(pausepoint.ChatSwitchParked)
	c.removeJournal(left.Host)
	c.h.forget(c)
	c.h.host.Events().Left(c.id, *to)
	return nil
}

// endJournal stops the agent whose journal mark names, if it runs, and removes its journal.
func (c *chat) endJournal(ctx context.Context, mark string) {
	incarnation, id, ok := acpconn.JournalOf(mark)
	if !ok {
		return
	}
	hosts, err := c.h.deps.Hosts()
	if err != nil {
		return
	}
	host, err := hosts.Find(incarnation)
	if err != nil {
		return
	}
	if _, err := os.Stat(host.AgentDir(id)); errors.Is(err, os.ErrNotExist) {
		return
	}
	if err := host.Stop(ctx, id); err != nil {
		c.h.host.Logf("%s: chat %s: stop agent %s another harness left: %v", c.h.def.ID(), c.id, id, err)
	}
	_ = os.RemoveAll(host.AgentDir(id))
}
