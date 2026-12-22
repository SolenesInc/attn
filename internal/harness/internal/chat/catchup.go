package chat

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
)

// catchUpChars bounds what a harness a chat switches to is told it missed. It keeps the first message the person sent, or else attn's first,
// since then and the newest entries that fit, and says how many it left out. Receipt: rendered so, with outputs cut
// at catchUpOutputChars, 65% of 800 real Claude Code transcripts fit whole (p50 39,559 chars).
const catchUpChars = 100_000

// catchUpOutputChars bounds one call's output in a catch-up. Receipt: 90% of 197,746 real Claude Code tool outputs fit
// (p90 1,943 chars, p99 14,411).
const catchUpOutputChars = 2_000

var toldKinds = []chatlog.Kind{chatlog.KindUser, chatlog.KindAttn, chatlog.KindAssistant, chatlog.KindCall, chatlog.KindCard}

func CatchUp(ctx context.Context, log *chatlog.Chat, owed int64, tools bool) (string, error) {
	return renderCatchUp(ctx, log, owed, catchUpChars, tools)
}

// renderCatchUp tells the messages and calls of the chat after seq owed, oldest first, with no reasoning, within
// budget characters. A harness that takes attn's tools is told where the whole chat is.
func renderCatchUp(ctx context.Context, log *chatlog.Chat, owed int64, budget int, tools bool) (string, error) {
	first, hasFirst, err := log.First(ctx, owed, chatlog.KindUser)
	if err == nil && !hasFirst {
		first, hasFirst, err = log.First(ctx, owed, chatlog.KindAttn)
	}
	if err != nil {
		return "", err
	}
	firstText := ""
	if hasFirst {
		firstText = told(log, first.Data)
		budget -= len(firstText)
	}
	var beforeFirst, afterFirst []string
	oldestBefore, oldestAfter := int64(0), int64(0)
	whole, silent := false, false
	for before := int64(0); !whole; {
		page, err := log.Page(ctx, before, PageSize)
		if err != nil {
			return "", err
		}
		full := false
		for i := len(page.Entries) - 1; i >= 0 && !full; i-- {
			e := page.Entries[i]
			if e.Seq <= owed {
				whole = true
				break
			}
			if hasFirst && e.Seq == first.Seq {
				continue
			}
			switch d := e.Data.(type) {
			case chatlog.End:
				silent = d.Outcome == chatlog.NoReply
			case chatlog.Assistant:
				if silent {
					continue
				}
			}
			text := told(log, e.Data)
			if text == "" {
				continue
			}
			if len(text) > budget {
				full = true
				break
			}
			budget -= len(text)
			if hasFirst && e.Seq < first.Seq {
				beforeFirst = append(beforeFirst, text)
				oldestBefore = e.Seq
			} else {
				afterFirst = append(afterFirst, text)
				oldestAfter = e.Seq
			}
		}
		if full {
			break
		}
		if len(page.Entries) < PageSize {
			whole = true
		}
		if len(page.Entries) > 0 {
			before = page.Entries[0].Seq
		}
	}
	slices.Reverse(beforeFirst)
	slices.Reverse(afterFirst)

	omitted := func(after, before int64) (string, error) {
		n, err := log.Count(ctx, after, before, toldKinds...)
		if err != nil || n == 0 {
			return "", err
		}
		return fmt.Sprintf("[%d entries left out here]", n), nil
	}

	var kept []string
	if hasFirst {
		if !whole {
			upTo := first.Seq
			if oldestBefore > 0 {
				upTo = oldestBefore
			}
			note, err := omitted(owed, upTo)
			if err != nil {
				return "", err
			}
			if note != "" {
				kept = append(kept, note)
			}
		}
		kept = append(kept, beforeFirst...)
		kept = append(kept, firstText)
		if !whole && oldestBefore == 0 {
			upTo := oldestAfter
			if len(afterFirst) == 0 {
				upTo = 1<<63 - 1
			}
			note, err := omitted(first.Seq, upTo)
			if err != nil {
				return "", err
			}
			if note != "" {
				kept = append(kept, note)
			}
		}
		kept = append(kept, afterFirst...)
	} else {
		if !whole {
			upTo := oldestAfter
			if len(afterFirst) == 0 {
				upTo = 1<<63 - 1
			}
			note, err := omitted(owed, upTo)
			if err != nil {
				return "", err
			}
			if note != "" {
				kept = append(kept, note)
			}
		}
		kept = append(kept, afterFirst...)
	}
	if len(kept) == 0 {
		return "", nil
	}
	header := "This chat switched to you from another harness. These are the messages and calls since you last took part in it, oldest first, without reasoning. They are context, not a request."
	if tools {
		header += " attn's session_transcript reads the whole chat."
	}
	return header + "\n\n" + strings.Join(kept, "\n\n"), nil
}

func told(log *chatlog.Chat, d chatlog.Data) string {
	switch d := d.(type) {
	case chatlog.User:
		return "<user>\n" + Written(log, d.Text, d.Pictures) + "\n</user>"
	case chatlog.Attn:
		return fmt.Sprintf("<attn from=%q>\n%s\n</attn>", d.From.Name, d.Text)
	case chatlog.End:
		if d.Outcome == chatlog.NoReply {
			return "<assistant replied=\"nothing\"/>"
		}
	case chatlog.Assistant:
		if strings.TrimSpace(d.Text) == "" {
			return ""
		}
		return "<assistant>\n" + d.Text + "\n</assistant>"
	case chatlog.Call:
		var b strings.Builder
		fmt.Fprintf(&b, "<call name=%q status=%q>", d.Name, d.Status)
		if d.Subject != "" {
			b.WriteString("\n" + d.Subject)
		}
		for _, path := range d.Paths {
			if path != d.Subject {
				b.WriteString("\n" + path)
			}
		}
		if d.Output.Text != "" {
			b.WriteString("\n<output>\n" + cutOutput(d.Output.Text) + "\n</output>")
		}
		return b.String() + "\n</call>"
	case chatlog.Card:
		return fmt.Sprintf("<card screen=%q>\n%s\n</card>", d.Module+"/"+d.Screen, d.Text)
	}
	return ""
}

// Written is what the person wrote, naming the file of each picture sent with it, for a reader who takes only text.
func Written(log *chatlog.Chat, text string, pictures []protocol.ChatPicture) string {
	var parts []string
	if text != "" {
		parts = append(parts, text)
	}
	for _, picture := range pictures {
		parts = append(parts, "[picture: "+log.PicturePath(picture.ID)+"]")
	}
	return strings.Join(parts, "\n")
}

func cutOutput(text string) string {
	if len(text) <= catchUpOutputChars {
		return text
	}
	cut := catchUpOutputChars
	for cut > 0 && !utf8.RuneStart(text[cut]) {
		cut--
	}
	return text[:cut] + fmt.Sprintf("\n[%d more characters cut]", len(text)-cut)
}
