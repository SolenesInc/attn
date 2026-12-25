package chat

import (
	"math/rand/v2"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness/internal/rustvalues"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
)

// idleValue is a chat that attn compacts, by its number in the order that idleChats gives them. Rust goes through the
// same chats, so one that it alone compacts shows too.
type idleValue struct {
	Chat int `json:"chat"`
	// In is how many milliseconds from now attn compacts the idle chat, and -1 when it does not.
	In       int64 `json:"in"`
	OnReturn bool  `json:"on_return"`
}

const idleNow = 1_798_100_000_000

func idleChats(yield func(facts idleFacts, mode string)) {
	for _, outcome := range []chatlog.Outcome{chatlog.Answered, chatlog.NoReply, chatlog.Failed, chatlog.Interrupted, chatlog.CutShort, ""} {
		for _, used := range []int64{-1, 0, 199_999, 200_000, 900_000} {
			for _, flags := range []struct{ idle, compacted bool }{{true, false}, {true, true}, {false, false}, {false, true}} {
				for _, model := range []struct{ chat, end string }{{"a", "a"}, {"a", "b"}, {"", "b"}, {"a", ""}} {
					for _, expires := range []int64{0, -1, -idleNow - 5, 1, 60_000, 119_999, 120_000, 120_001, 3_600_000, -3_600_000} {
						for _, mode := range []string{setting.ChatIdleCompactionBeforeCacheExpires, setting.ChatIdleCompactionOnReturn, setting.ChatIdleCompactionNever, ""} {
							f := idleFacts{Idle: flags.idle, Compacted: flags.compacted, Model: model.chat, End: chatlog.End{Outcome: outcome, Model: model.end, CacheExpiresAt: idleNow + expires}}
							if used >= 0 {
								f.End.Context = &chatlog.Context{Used: used, Size: 1_000_000}
							}
							yield(f, mode)
						}
					}
				}
			}
		}
	}
}

type lineValue struct {
	Raw   string `json:"raw"`
	Kind  string `json:"kind,omitempty"`
	At    int64  `json:"at,omitempty"`
	Seq   int64  `json:"seq,omitempty"`
	PID   int    `json:"pid,omitempty"`
	Code  int    `json:"code,omitempty"`
	Text  string `json:"text,omitempty"`
	Error string `json:"error,omitempty"`
}

// journalLines are lines that a host writes, and the same with a part lost, doubled or changed.
func journalLines(r *rand.Rand) []string {
	whole := []string{
		"s 1798100000000 4242", "< 1798100000001 {\"type\":\"result\"}", "u 1798100000002 half a li", "> 1798100000003 17 {\"id\":1}",
		"x 1798100000004 0", "x 1798100000005 -1", "x 1798100000006 137", "<  double", "> 5 6", "> 5", "< 5", "s 5", "x 5 ", "", " ", "x", "< ",
		"s 9223372036854775807 9223372036854775807", "s 9223372036854775808 1", "s +5 +6", "s -5 -6", "s 1_0 2", "s 0x10 2", "x 1 2 3", "? 1 2",
		"< 1 größer\t\"quoted\"", "bad " + strings.Repeat("é", 130),
	}
	lines := append([]string{}, whole...)
	for range 300 {
		line := []rune(whole[r.IntN(len(whole))])
		for range 1 + r.IntN(2) {
			if len(line) == 0 {
				break
			}
			at := r.IntN(len(line))
			switch r.IntN(4) {
			case 0:
				line = append(line[:at:at], line[at+1:]...)
			case 1:
				line = line[:at]
			case 2:
				line = append(line[:at+1:at+1], line[at:]...)
			default:
				line[at] = []rune(" 0-x<>su")[r.IntN(8)]
			}
		}
		lines = append(lines, string(line))
	}
	return lines
}

type spentValue struct {
	Ends  []chatlog.End             `json:"ends"`
	Spent []sessioncost.Observation `json:"spent"`
}

func someEnds(r *rand.Rand) []chatlog.End {
	ends := make([]chatlog.End, 1+r.IntN(6))
	for i := range ends {
		ends[i] = chatlog.End{Outcome: chatlog.Answered, Harness: []string{"claude", "codex"}[r.IntN(2)], Model: []string{"", "small", "large"}[r.IntN(3)]}
		if r.IntN(4) > 0 {
			ends[i].Usage = &chatlog.Usage{Input: int64(r.IntN(3)) * 10, Output: int64(r.IntN(3)), CachedRead: int64(r.IntN(2)) * 7, CachedWrite: int64(r.IntN(2)) * 3}
		}
		if r.IntN(3) > 0 {
			ends[i].Cost = &chatlog.Cost{Amount: float64(r.IntN(100)) / 64, Currency: []string{"USD", "USD", "USD", "EUR"}[r.IntN(4)]}
		}
	}
	return ends
}

type cutValue struct {
	Part  string `json:"part"`
	Times int    `json:"times"`
	Bytes int    `json:"bytes"`
	End   string `json:"end"`
}

func TestRustKnowsWhatGoAnswersForChats(t *testing.T) {
	var values struct {
		Idle  []idleValue  `json:"idle"`
		Lines []lineValue  `json:"lines"`
		Spent []spentValue `json:"spent"`
		Cuts  []cutValue   `json:"cuts"`
	}
	now, chat := time.UnixMilli(idleNow), -1
	idleChats(func(facts idleFacts, mode string) {
		chat++
		value := idleValue{Chat: chat, In: -1, OnReturn: returnCompaction(facts, mode, now)}
		if at, ok := idleCompaction(facts, mode, now); ok {
			value.In = at.Sub(now).Milliseconds()
		}
		if value.In >= 0 || value.OnReturn {
			values.Idle = append(values.Idle, value)
		}
	})
	r := rand.New(rand.NewPCG(1, 2))
	for _, raw := range journalLines(r) {
		value := lineValue{Raw: raw}
		line, err := ParseJournalLine([]byte(raw))
		if err != nil {
			value.Error = err.Error()
		} else {
			value.Kind, value.At, value.Seq, value.PID, value.Code, value.Text = string(line.Kind), line.At, line.Seq, line.PID, line.Code, string(line.Text)
		}
		values.Lines = append(values.Lines, value)
	}
	for range 80 {
		ends := someEnds(r)
		entries := make([]chatlog.Entry, len(ends))
		for i, end := range ends {
			entries[i] = chatlog.Entry{ID: string(rune('a' + i)), Data: end}
		}
		values.Spent = append(values.Spent, spentValue{ends, spentBy(entries)})
	}
	for _, part := range []string{"a", "é", "語", "🦀", "ab語"} {
		for _, times := range []int{0, 1, 499, 500, 501, 667, 1000, 1001, 2000, 2001} {
			cut := cutOutput(strings.Repeat(part, times))
			tail := []rune(cut)
			values.Cuts = append(values.Cuts, cutValue{part, times, len(cut), string(tail[max(0, len(tail)-40):])})
		}
	}
	rustvalues.ChatsMatch(t, "chat.json", values)
}
