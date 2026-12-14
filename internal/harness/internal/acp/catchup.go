package acp

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/chatlog"
)

// catchUpChars bounds what a harness a chat switches to is told it missed. It keeps the first message the person sent
// since then and the newest entries that fit, and says how many it left out. Receipt: rendered so, with outputs cut
// at catchUpOutputChars, 65% of 800 real Claude Code transcripts fit whole (p50 39,559 chars).
const catchUpChars = 100_000

// catchUpOutputChars bounds one call's output in a catch-up. Receipt: 90% of 197,746 real Claude Code tool outputs fit
// (p90 1,943 chars, p99 14,411).
const catchUpOutputChars = 2_000

var toldKinds = []chatlog.Kind{chatlog.KindUser, chatlog.KindAssistant, chatlog.KindCall}

// catchUp is what the chat's harness is owed of the entries after seq owed, in front of its next prompt.
func (h *handler) catchUp(ctx context.Context, owed int64) (string, error) {
	return renderCatchUp(ctx, h.c.log, owed, catchUpChars, len(h.tools()) > 0)
}

// renderCatchUp tells the messages and calls of the chat after seq owed, oldest first, with no reasoning, within
// budget characters. A harness that takes attn's tools is told where the whole chat is.
func renderCatchUp(ctx context.Context, log *chatlog.Chat, owed int64, budget int, tools bool) (string, error) {
	first, hasFirst, err := log.First(ctx, owed, chatlog.KindUser)
	if err != nil {
		return "", err
	}
	firstText := ""
	if hasFirst {
		firstText = told(first.Data)
		budget -= len(firstText)
	}
	var kept []string
	oldest, whole := int64(0), false
	for before := int64(0); !whole; {
		page, err := log.Page(ctx, before, pageSize)
		if err != nil {
			return "", err
		}
		full := false
		for i := len(page.Entries) - 1; i >= 0 && !full; i-- {
			e := page.Entries[i]
			if e.Seq <= owed || hasFirst && e.Seq == first.Seq {
				whole = true
				break
			}
			text := told(e.Data)
			if text == "" {
				continue
			}
			if len(text) > budget {
				full = true
				break
			}
			budget -= len(text)
			kept = append(kept, text)
			oldest = e.Seq
		}
		if full {
			break
		}
		if len(page.Entries) < pageSize {
			whole = true
		}
		if len(page.Entries) > 0 {
			before = page.Entries[0].Seq
		}
	}
	slices.Reverse(kept)
	if hasFirst {
		if !whole {
			upTo := oldest
			if len(kept) == 0 {
				upTo = 1<<63 - 1
			}
			left, err := log.Count(ctx, first.Seq, upTo, toldKinds...)
			if err != nil {
				return "", err
			}
			if left > 0 {
				kept = append([]string{fmt.Sprintf("[%d entries left out here]", left)}, kept...)
			}
		}
		kept = append([]string{firstText}, kept...)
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

// told is how the catch-up tells an entry, or nothing for an entry it leaves out.
func told(d chatlog.Data) string {
	switch d := d.(type) {
	case chatlog.User:
		return "<user>\n" + d.Text + "\n</user>"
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
	}
	return ""
}

// cutOutput is a call's output as a catch-up tells it: its start, and how much it cut.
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
