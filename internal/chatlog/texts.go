package chatlog

import (
	"context"
	"math"
	"strings"

	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/statemarker"
)

// Texts tells which texts of one run are messages for the person, from every entry of the run that it heard. The other
// texts with words fold in with the run's steps.
type Texts struct {
	// Value is the run's bot_chat_shows. Empty reads as all.
	Value   string
	outcome Outcome
	// card is whether the agent put a card into the run.
	card   bool
	newest Entry
	sent   Entry
}

func HasWords(text string) bool { return strings.TrimSpace(statemarker.Strip(text)) != "" }

func (t *Texts) Hear(e Entry) {
	switch d := e.Data.(type) {
	case End:
		t.Value, t.outcome = d.Shows, d.Outcome
	case Card:
		t.card = t.card || d.ByAgent && d.Run != ""
	case Assistant:
		if !HasWords(d.Text) {
			return
		}
		t.newest = newer(t.newest, e)
		if d.Sent {
			t.sent = newer(t.sent, e)
		}
	}
}

// Join adds what another part of the same run told.
func (t *Texts) Join(part Texts) {
	if part.Value != "" {
		t.Value = part.Value
	}
	if part.outcome != "" {
		t.outcome = part.outcome
	}
	t.card = t.card || part.card
	t.newest, t.sent = newer(t.newest, part.newest), newer(t.sent, part.sent)
}

func newer(a, b Entry) Entry {
	if b.Seq > a.Seq {
		return b
	}
	return a
}

func (t Texts) Folds() bool {
	return t.Value == setting.BotChatShowsLast || t.Value == setting.BotChatShowsSent
}

// Newest is the newest text of a run that folds which is a message.
func (t Texts) Newest() (Entry, bool) {
	newest := t.newest
	sentNothing := t.outcome == Answered && t.sent.Seq == 0 && !t.card
	switch {
	case t.outcome == NoReply:
		newest = Entry{}
	case t.Value == setting.BotChatShowsSent && !sentNothing:
		newest = t.sent
	}
	return newest, newest.Seq != 0
}

func (t Texts) Message(e Entry) bool {
	said, ok := e.Data.(Assistant)
	switch {
	case !ok || t.outcome == NoReply:
		return false
	case !t.Folds():
		return true
	case t.Value == setting.BotChatShowsSent && said.Sent:
		return HasWords(said.Text)
	}
	newest, ok := t.Newest()
	return ok && newest.Seq == e.Seq
}

// TextsBefore is what the entries before that place tell of the texts of the run that is open there.
func (c *Chat) TextsBefore(ctx context.Context, before int64) (Texts, error) {
	ended, err := c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq >= ? AND kind = ? ORDER BY seq LIMIT 1`, c.id, before, KindEnd)
	if err != nil {
		return Texts{}, err
	}
	texts := Texts{Value: ended.Applied.Shows}
	for _, e := range ended.Entries {
		texts.Value = e.Data.(End).Shows
	}
	if !texts.Folds() {
		return texts, nil
	}
	told, err := c.readEntries(ctx, `SELECT seq, id, kind, data, changed FROM entry WHERE chat = ? AND seq < ? AND kind IN (?, ?)
		AND seq > COALESCE((SELECT seq FROM entry WHERE chat = ? AND seq < ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq`,
		c.id, before, KindAssistant, KindCard, c.id, before, KindEnd)
	for _, e := range told.Entries {
		texts.Hear(e)
	}
	return texts, err
}

// OpenTexts is what the open run tells of its texts.
func (c *Chat) OpenTexts(ctx context.Context) (Texts, error) {
	return c.TextsBefore(ctx, math.MaxInt64)
}

// TextsUntil is what the whole run that end ended tells of its texts.
func (c *Chat) TextsUntil(ctx context.Context, end Entry) (Texts, error) {
	var texts Texts
	texts.Hear(end)
	if !texts.Folds() {
		return texts, nil
	}
	texts, err := c.TextsBefore(ctx, end.Seq)
	texts.Hear(end)
	return texts, err
}
