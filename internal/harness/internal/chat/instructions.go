package chat

import (
	"context"
	"math"
	"strconv"

	"github.com/victorarias/attn/internal/chatlog"
)

func InstructionsOf(ctx context.Context, log *chatlog.Chat) (int, error) {
	return lastGiven(ctx, log, InstructionsAfter)
}

func instructionsInSystem(ctx context.Context, log *chatlog.Chat) (int, error) {
	return lastGiven(ctx, log, func(given int, n chatlog.Notice) int {
		if n.Instructions != nil {
			return *n.Instructions
		}
		return given
	})
}

func lastGiven(ctx context.Context, log *chatlog.Chat, after func(int, chatlog.Notice) int) (int, error) {
	marks, err := log.Marks(ctx, math.MaxInt64)
	if err != nil {
		return 0, err
	}
	given := 0
	for _, e := range marks.Entries {
		if n, ok := e.Data.(chatlog.Notice); ok {
			given = after(given, n)
		}
	}
	return given, nil
}

const NoInstructions = -1

func InstructionsAfter(given int, n chatlog.Notice) int {
	switch {
	case n.Instructions != nil:
		return *n.Instructions
	case n.Event == chatlog.NoticeCompacted:
		return NoInstructions
	}
	return given
}

func GaveInstructions(key string, version int, at int64) chatlog.Change {
	return chatlog.Add{ID: "instructions/" + key + "/" + strconv.Itoa(version), Data: chatlog.Notice{Event: chatlog.NoticeInstructions, Instructions: &version, At: at}}
}

func (c *Chat) InstructionsVersion() int { return c.h.host.Sessions().InstructionsVersion(c.id) }

func (c *Chat) stopIfBehind(ctx context.Context) {
	if !c.h.mapper(c).InstructionsInSystem() {
		return
	}
	want := c.InstructionsVersion()
	if want == 0 {
		return
	}
	if given, err := instructionsInSystem(ctx, c.log); err != nil || given >= want {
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

func instructedAtSpawn(agent string, version int, at int64) []chatlog.Change {
	if version == 0 {
		return nil
	}
	return []chatlog.Change{GaveInstructions(agent, version, at)}
}
