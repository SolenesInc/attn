package daemon

import (
	"cmp"
	"context"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/setting"
)

type botChatProps struct {
	Shows  string `json:"shows"`
	Texts  int    `json:"texts"`
	Hidden int    `json:"hidden"`
}

func (d *Daemon) botChatProps(session protocol.SessionID, run sessionmonitor.Run) *botChatProps {
	if !d.monitors().monitor(session).Policy().Bot {
		return nil
	}
	log, err := d.chatLog()
	if err != nil {
		return nil
	}
	props, err := botChatTexts(d.life.Context(), log.Chat(string(session)), run)
	if err != nil {
		d.logf("analytics: count the texts of the bot chat %s: %v", session, err)
		return nil
	}
	return props
}

// botChatTexts counts the texts of every turn that the chat ended during the run, and of the turn that a close cut off.
func botChatTexts(ctx context.Context, chat *chatlog.Chat, run sessionmonitor.Run) (*botChatProps, error) {
	texts, err := chat.OpenTexts(ctx)
	if err != nil {
		return nil, err
	}
	props := &botChatProps{}
	counts := run.Ended == sessionmonitor.RunEndClosed
	for before := chatlog.Newest; ; {
		page, err := chat.Page(ctx, before, talkPage)
		if err != nil {
			return nil, err
		}
		for _, entry := range slices.Backward(page.Entries) {
			switch data := entry.Data.(type) {
			case chatlog.End:
				if data.At < run.StartedAt.UnixMilli() {
					return props.under(texts.Value), nil
				}
				if texts, err = chat.TextsUntil(ctx, entry); err != nil {
					return nil, err
				}
				if counts = data.At <= run.EndedAt.UnixMilli(); counts {
					props.Shows = cmp.Or(props.Shows, texts.Value)
				}
			case chatlog.Assistant:
				if !counts || !chatlog.HasWords(data.Text) {
					continue
				}
				props.Texts++
				if !texts.Message(entry) {
					props.Hidden++
				}
			}
		}
		if len(page.Entries) < talkPage {
			return props.under(texts.Value), nil
		}
		before = page.Entries[0].Seq
	}
}

func (p *botChatProps) under(value string) *botChatProps {
	p.Shows = cmp.Or(p.Shows, value, setting.BotChatShowsAll)
	return p
}
