package chat

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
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
		from := fromModel(head)
		id, err := pickID("model")
		if err != nil {
			return err
		}
		picked := chatlog.Model{Harness: to.Harness, ID: to.Model, Effort: to.Effort}
		who := h.person()
		notice := chatlog.Notice{Event: chatlog.NoticeModel, Author: &who, Text: switched(who.Name, from, picked) + modeAfterSwitch(head.Desired.PermissionMode, to.Harness), Model: &picked, At: c.Now()}
		shows := c.Shows()
		next := chatlog.Desired{
			Harness:             to.Harness,
			Model:               to.Model,
			Effort:              to.Effort,
			InstructionsVersion: c.InstructionsVersion(shows),
			PermissionMode:      head.Desired.PermissionMode,
			Shows:               shows,
		}
		if _, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Add{ID: id, Data: notice}}, Leaving: &to, Desired: &next}); err != nil {
			return err
		}
		crashpoint.At(pausepoint.ChatSwitchLeaving)
	}
	c.disarmCompactTimer()
	return c.start(ctx)
}

func switching(s harness.SessionID, to harness.Choice) error {
	return fmt.Errorf("chat %s is switching to %s: pick again once it has", s, displayName(to.Harness))
}

func switched(who string, from *chatlog.Model, to chatlog.Model) string {
	text := who + " switched "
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
	if def, known := chatdef.Of(id); known {
		return def.Harness.DisplayName
	}
	return string(id)
}

func (c *Chat) leavesFor(head chatlog.Head) *harness.Choice {
	if to := head.LeavingFor; to != nil && to.Harness != c.h.def.ID() {
		return to
	}
	return nil
}

func (c *Chat) claim(ctx context.Context) error {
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

func (c *Chat) notHeld(head chatlog.Head) error {
	if head.Harness != "" && head.Harness != c.h.def.ID() {
		return fmt.Errorf("%s holds chat %s, not %s", displayName(head.Harness), c.id, c.h.def.Harness.DisplayName)
	}
	if to := c.leavesFor(head); to != nil {
		return switching(c.id, *to)
	}
	return fmt.Errorf("%s does not hold chat %s", c.h.def.Harness.DisplayName, c.id)
}

func (c *Chat) holdLocked(ctx context.Context, head chatlog.Head) (bool, error) {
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
	c.endJournal(left.Host)
	return true, nil
}

func (c *Chat) parkLocked(ctx context.Context) error {
	c.stopCompactTimerLocked()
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

func (c *Chat) endJournal(mark string) {
	incarnation, id, ok := JournalOf(mark)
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
	err = host.Stop(c.h.host.Life().Context(), id)
	if err != nil {
		c.h.host.Logf("%s: chat %s: stop agent %s another harness left: %v", c.h.def.ID(), c.id, id, err)
	}
	if err != nil && !errors.Is(err, harnesshost.ErrGone) && !errors.Is(err, harnesshost.ErrAgentNotFound) {
		return
	}
	_ = os.RemoveAll(host.AgentDir(id))
}
