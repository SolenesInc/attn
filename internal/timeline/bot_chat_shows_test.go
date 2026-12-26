package timeline_test

import (
	"context"
	"fmt"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/timeline"
)

func runsWith(t *testing.T, chat *chatlog.Chat, shows string) {
	t.Helper()
	if _, err := chat.Commit(context.Background(), chatlog.Batch{Applied: &chatlog.Applied{Agent: "agent-" + shows, Shows: shows}}); err != nil {
		t.Fatal(err)
	}
}

func text(id, words string, at int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.Assistant{Text: words, At: at}}
}

func sentText(id string, at int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.Assistant{Text: "sent " + id, Sent: true, At: at}}
}

func done(id string, at int64) chatlog.Add {
	return call(id, chatlog.ToolRead, id+".go", chatlog.CallDone, at)
}

func card(id string, at int64) chatlog.Place {
	return chatlog.Place{ID: id, Card: chatlog.Card{Module: "bots", Screen: "ask", Text: "Which one?", ByAgent: true, At: at}}
}

func record(id string, at int64) chatlog.Place {
	return chatlog.Place{ID: id, Card: chatlog.Card{Module: "bots", Screen: "change", Text: "Made the routine Mail", At: at}}
}

func ended(id, shows string, outcome chatlog.Outcome, at int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.End{Outcome: outcome, Shows: shows, At: at}}
}

// laid is the rows by their ids, with what a screen reads when it opens a work row in the row's place.
func laid(t *testing.T, chat *chatlog.Chat, rows []map[string]any) string {
	t.Helper()
	var out []string
	for _, r := range rows {
		id := fmt.Sprint(r["id"])
		if r["_tag"] == "work" {
			span := readRows(t, chat, timeline.Query{From: int64(r["from"].(float64)), To: int64(r["to"].(float64)), Work: id})
			var held []string
			for _, step := range span {
				held = append(held, fmt.Sprint(step["id"]))
			}
			id = "[" + strings.Join(held, " ") + "]"
		}
		out = append(out, id)
	}
	return strings.Join(out, " ")
}

func TestEachTextOfABotsRunSitsWhereTheRunsBotChatShowsPutsIt(t *testing.T) {
	steps := []chatlog.Change{user("u", "go", 1000), text("a", "On it.", 1100), done("c1", 1200), done("c2", 1300), text("b", "Halfway.", 1400), done("c3", 1500), text("c", "Done.", 1600)}
	twoTexts := []chatlog.Change{user("u", "go", 1000), text("a", "On it.", 1100), text("b", "Done.", 1200)}
	sent := []chatlog.Change{user("u", "go", 1000), text("a", "On it.", 1100), done("c1", 1200), sentText("s1", 1300), done("c2", 1400), sentText("s2", 1500), text("b", "I told them.", 1600)}
	asked := []chatlog.Change{user("u", "go", 1000), text("a", "On it.", 1100), card("k", 1200), text("b", "I asked them.", 1300)}
	changed := []chatlog.Change{user("u", "go", 1000), text("a", "On it.", 1100), record("k", 1200), text("b", "It runs at 8.", 1300)}
	for _, test := range []struct {
		name, shows string
		run         []chatlog.Change
		open        string
		outcome     chatlog.Outcome
		over        string
	}{
		{"last folds every text but the newest", "last", steps, "u [a c1 c2 b c3] c", chatlog.Answered, "u [a c1 c2 b c3] c e"},
		{"last folds a text with no call beside it", "last", twoTexts, "u [a] b", chatlog.Answered, "u [a] b e"},
		{"last keeps the newest text of a run that was stopped", "last", twoTexts, "u [a] b", chatlog.Interrupted, "u [a] b e"},
		{"last passes over a newest text with no words", "last", append(slices.Clone(twoTexts), text("blank", " \n", 1300)), "u [a] b", chatlog.Answered, "u [a] b e"},
		{"last keeps the newest text while a call goes on after it", "last", append(slices.Clone(twoTexts), done("c1", 1300)), "u [a] b c1", chatlog.Answered, "u [a] b c1 e"},
		{"last shows a card", "last", asked, "u [a] b k", chatlog.Answered, "u [a] b e k"},
		{"all shows every text", "all", steps, "u a [c1 c2] b c3 c", chatlog.Answered, "u a [c1 c2] b c3 c e"},
		{"a run without a value shows every text", "", steps, "u a [c1 c2] b c3 c", chatlog.Answered, "u a [c1 c2] b c3 c e"},
		{"sent shows what was sent", "sent", sent, "u [a c1] s1 c2 s2 [b]", chatlog.Answered, "u [a c1] s1 c2 s2 [b] e"},
		{"sent shows the newest text of an answered run that sent nothing", "sent", steps, "u [a c1 c2 b c3 c]", chatlog.Answered, "u [a c1 c2 b c3] c e"},
		{"sent shows a card and no text beside it", "sent", asked, "u [a b] k", chatlog.Answered, "u [a b] e k"},
		{"sent shows the newest text beside the record of a change", "sent", changed, "u [a b] k", chatlog.Answered, "u [a] b e k"},
		{"sent shows no text of a run that was stopped", "sent", twoTexts, "u [a b]", chatlog.Interrupted, "u [a b] e"},
		{"sent shows no text of a run that failed", "sent", twoTexts, "u [a b]", chatlog.Failed, "u [a b] e"},
		{"sent folds a text before a call that still runs", "sent", append(slices.Clone(twoTexts), call("c1", chatlog.ToolExecute, "make", chatlog.CallRunning, 1300)), "u [a b] c1", chatlog.CutShort, "u [a b c1] e"},
	} {
		t.Run(test.name, func(t *testing.T) {
			chat, s := openChat(t)
			runsWith(t, chat, test.shows)
			s.pull()
			for _, change := range test.run {
				commit(t, chat, change)
				s.pull()
				read, _ := readPage(t, chat, timeline.Query{})
				if got, want := laid(t, chat, s.rows()), laid(t, chat, read); got != want {
					t.Fatalf("after %v the screen is laid out %q, want %q as the log is", change, got, want)
				}
			}
			if got := laid(t, chat, s.rows()); got != test.open {
				t.Errorf("while it runs the chat is laid out %q, want %q", got, test.open)
			}
			commit(t, chat, ended("e", test.shows, test.outcome, 2000))
			s.pull()
			s.matches()
			if got := laid(t, chat, s.rows()); got != test.over {
				t.Errorf("once it is over the chat is laid out %q, want %q", got, test.over)
			}
			paged, _ := readPage(t, chat, timeline.Query{})
			if !reflect.DeepEqual(paged, s.rows()) {
				t.Errorf("a page of the chat holds %v, want the screen's rows %v", paged, s.rows())
			}
		})
	}
}

func TestACardFromBeforeABotsRunLeavesTheRunsNewestTextAMessage(t *testing.T) {
	chat, s := openChat(t)
	runsWith(t, chat, "sent")
	commit(t, chat, card("k", 900), user("u", "go", 1000), text("a", "On it.", 1100), text("b", "Done.", 1200), ended("e", "sent", chatlog.Answered, 1300))
	s.pull()
	if got, want := laid(t, chat, s.rows()), "k u [a] b e"; got != want {
		t.Fatalf("the chat is laid out %q, want %q", got, want)
	}
	s.matches()
}

func TestARunThatABotEndedWithNoReplyShowsNoText(t *testing.T) {
	for _, shows := range []string{"last", "sent"} {
		t.Run(shows, func(t *testing.T) {
			chat, s := openChat(t)
			runsWith(t, chat, shows)
			s.pull()
			commit(t, chat, chatlog.Add{ID: "n", Data: chatlog.Attn{Input: "n", Held: true, From: protocol.ChatFrom{Kind: protocol.ChatFromKindAttn, Name: "attn"}, Text: "check the build", At: 1000}},
				text("a", "Reading.", 1100), done("c1", 1200), text("b", "Nothing new.", 1300), chatlog.Note{Notice: chatlog.Notice{Event: chatlog.NoticeHidden, At: 1400}})
			s.pull()
			if got := laid(t, chat, s.rows()); got != "" {
				t.Fatalf("while the bot may hide the run the chat is laid out %q, want nothing", got)
			}
			commit(t, chat, ended("e", shows, chatlog.NoReply, 1500))
			s.pull()
			read, _ := readPage(t, chat, timeline.Query{})
			if got, paged := laid(t, chat, s.rows()), laid(t, chat, read); got != paged || strings.Contains(got, "a") || strings.Contains(got, "b") {
				t.Fatalf("the hidden run is laid out %q on the screen and %q on a page, want none of its texts", got, paged)
			}
		})
	}
}

func TestAWorkRowThatHoldsATextLastsUntilWhatFollowsIt(t *testing.T) {
	chat, s := openChat(t)
	runsWith(t, chat, "last")
	commit(t, chat, user("u", "go", 1000), text("a", "On it.", 1100), text("b", "Done.", 4100), ended("e", "last", chatlog.Answered, 5000))
	s.pull()
	want := map[string]any{"_tag": "work", "id": "w2", "from": 2.0, "to": 2.0, "calls": map[string]any{}, "files": 0.0, "ms": 3000.0}
	if got := s.rows()[1]; !reflect.DeepEqual(got, want) {
		t.Fatalf("the work row is %v, want %v", got, want)
	}
}

func TestAChangeOfBotChatShowsMovesNoTextOfARunThatIsOver(t *testing.T) {
	chat, s := openChat(t)
	var want string
	for i, shows := range []string{"last", "sent", "all"} {
		at := int64(1000 * (i + 1))
		id := func(name string) string { return name + shows }
		runsWith(t, chat, shows)
		commit(t, chat, user(id("u"), "go", at), text(id("a"), "On it.", at+1), text(id("b"), "Done.", at+2), ended(id("e"), shows, chatlog.Answered, at+3))
		first := "[" + id("a") + "]"
		if shows == "all" {
			first = id("a")
		}
		want += strings.Join([]string{id("u"), first, id("b"), id("e")}, " ") + " "
	}
	s.pull()
	for _, shows := range []string{"last", "sent", "all", ""} {
		runsWith(t, chat, shows)
		reopened := &screen{t: t, chat: chat, source: timeline.Source(chat, "chat-1", timeline.Harnesses{})}
		reopened.pull()
		if got := laid(t, chat, reopened.rows()); got != strings.TrimSpace(want) {
			t.Errorf("with an agent under %q the runs that are over are laid out %q, want %q", shows, got, want)
		}
	}
}

func TestABotsRunLongerThanTheWindowPlacesEachTextAsTheWholeRunDoes(t *testing.T) {
	const steps = 3 * timeline.WindowMax
	for _, test := range []struct {
		name, shows string
		texts       map[int]chatlog.Change
		end         bool
		want        []string
	}{
		{"last, with the newest text in the window", "last", map[int]chatlog.Change{5: text("a", "On it.", 5), steps - 60: text("b", "Halfway.", 6), steps - 2: text("c", "Done.", 7)}, true, []string{"c"}},
		{"last, with the newest text long before the window", "last", map[int]chatlog.Change{5: text("a", "On it.", 5), 9: text("b", "Halfway.", 6)}, true, []string{"b"}},
		{"last, while it runs", "last", map[int]chatlog.Change{5: text("a", "On it.", 5), steps - 2: text("c", "Done.", 7)}, false, []string{"c"}},
		{"sent, with the sent text long before the window", "sent", map[int]chatlog.Change{5: sentText("s", 5), steps - 2: text("c", "I told them.", 7)}, true, []string{"s"}},
		{"sent, with the sent text in the window", "sent", map[int]chatlog.Change{5: text("a", "On it.", 5), steps - 2: sentText("s", 7)}, true, []string{"s"}},
		{"sent, with nothing sent", "sent", map[int]chatlog.Change{5: text("a", "On it.", 5), steps - 2: text("c", "Done.", 7)}, true, []string{"c"}},
		{"sent, with nothing sent and the newest text before the window", "sent", map[int]chatlog.Change{5: text("a", "On it.", 5)}, true, []string{"a"}},
		{"sent, with nothing sent and a card long before the window", "sent", map[int]chatlog.Change{5: card("k", 5), steps - 2: text("c", "I asked them.", 7)}, true, nil},
		{"sent, while it runs", "sent", map[int]chatlog.Change{5: text("a", "On it.", 5), steps - 2: text("c", "Done.", 7)}, false, nil},
	} {
		t.Run(test.name, func(t *testing.T) {
			chat, watched := openChat(t)
			runsWith(t, chat, test.shows)
			watched.pull()
			commit(t, chat, user("u", "go", 1))
			for i := range steps {
				step := test.texts[i]
				if step == nil {
					step = done(fmt.Sprint("c", i), int64(10+i))
				}
				commit(t, chat, step)
				watched.pull()
			}
			if test.end {
				commit(t, chat, ended("e", test.shows, chatlog.Answered, 9000))
				watched.pull()
			}
			watched.matches()
			reopened := &screen{t: t, chat: chat, source: timeline.Source(chat, "chat-1", timeline.Harnesses{})}
			reopened.pull()
			reopened.matches()
			for name, s := range map[string]*screen{"a screen that watched it": watched, "a screen that opens now": reopened} {
				before, _ := s.held["before"].(float64)
				if before == 0 {
					t.Fatalf("%s holds the whole run, want a window that starts inside it", name)
				}
				rows := s.rows()
				for before != 0 {
					page, next := readPage(t, chat, timeline.Query{To: int64(before)})
					rows, before = append(page, rows...), float64(next)
				}
				var messages []string
				for _, r := range rows {
					if r["_tag"] == "assistant" {
						messages = append(messages, fmt.Sprint(r["id"]))
					}
				}
				if !slices.Equal(messages, test.want) {
					t.Errorf("%s and its pages show the messages %q, want %q", name, messages, test.want)
				}
				if all := laid(t, chat, rows); strings.Count(all, "[") == 0 {
					t.Errorf("%s has no work row: %s", name, all)
				}
			}
		})
	}
}
