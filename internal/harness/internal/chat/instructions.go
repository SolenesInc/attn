package chat

import (
	"context"
	"math"
	"strconv"

	"github.com/victorarias/attn/internal/chatlog"
)

func InstructionsOf(ctx context.Context, log *chatlog.Chat) (int, error) {
	marks, err := log.Marks(ctx, math.MaxInt64)
	if err != nil {
		return 0, err
	}
	given := 0
	for _, e := range marks.Entries {
		if n, ok := e.Data.(chatlog.Notice); ok && n.Instructions != nil {
			given = *n.Instructions
		}
	}
	return given, nil
}

func GaveInstructions(agent string, version int, at int64) chatlog.Change {
	return chatlog.Add{ID: "instructions/" + agent + "/" + strconv.Itoa(version), Data: chatlog.Notice{Event: chatlog.NoticeInstructions, Instructions: &version, At: at}}
}

func (c *Chat) InstructionsVersion() int { return c.h.host.Sessions().InstructionsVersion(c.id) }

func (c *Chat) instructionsBehind(ctx context.Context) bool {
	if !c.h.mapper(c).InstructionsAtSpawn() {
		return false
	}
	want := c.InstructionsVersion()
	if want == 0 {
		return false
	}
	given, err := InstructionsOf(ctx, c.log)
	return err == nil && given < want
}

func (c *Chat) givenAtSpawn(ctx context.Context, agent string, version int) []chatlog.Change {
	if version == 0 || !c.h.mapper(c).InstructionsAtSpawn() {
		return nil
	}
	if given, err := InstructionsOf(ctx, c.log); err != nil || given == version {
		return nil
	}
	return []chatlog.Change{GaveInstructions(agent, version, c.Now())}
}

func (c *Chat) stopIfBehind(ctx context.Context) {
	if !c.instructionsBehind(ctx) {
		return
	}
	if running, err := runOpen(ctx, c.log); err != nil || running {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.agent == nil || c.ending || c.closing {
		return
	}
	c.stopLocked(*c.agent)
	c.again = true
}

func lastRunFailed(ctx context.Context, log *chatlog.Chat) bool {
	page, err := log.Page(ctx, 0, PageSize)
	if err != nil {
		return false
	}
	for i := len(page.Entries) - 1; i >= 0; i-- {
		switch d := page.Entries[i].Data.(type) {
		case chatlog.End:
			return d.Outcome == chatlog.Failed
		case chatlog.User:
			return false
		}
	}
	return false
}
