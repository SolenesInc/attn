package chat

import (
	"context"

	"github.com/victorarias/attn/internal/chatlog"
)

func (c *Chat) InstructionsVersion() int { return c.h.host.Sessions().InstructionsVersion(c.id) }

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
