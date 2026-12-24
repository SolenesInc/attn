package timeline_test

import (
	"context"
	"encoding/json"
	"fmt"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/timeline"
	"github.com/victorarias/attn/internal/timeline/timelinetest"
)

// screen is a courier's screen reduced to what it holds: each load applied in turn, as the app applies it.
type screen struct {
	t      *testing.T
	chat   *chatlog.Chat
	source courier.Source
	held   map[string]any
}

func openChat(t *testing.T) (*chatlog.Chat, *screen) {
	t.Helper()
	log, err := chatlog.Open(filepath.Join(t.TempDir(), "chatlog.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { log.Close() })
	chat := log.Chat("chat-1")
	return chat, &screen{t: t, chat: chat, source: timeline.Source(chat, "chat-1", timeline.Harnesses{})}
}

// pull applies the source's next load and answers it; the source answers at once when the log moved since its last
// load.
func (s *screen) pull() map[string]any {
	s.t.Helper()
	load, fresh, err := s.source(context.Background())
	if err != nil {
		s.t.Fatal(err)
	}
	item := decodeLoad(s.t, load)
	switch item["_tag"] {
	case "timeline":
		if !fresh || s.held != nil {
			s.t.Fatalf("a timeline after the first load: %s", load)
		}
		s.held = item["timeline"].(map[string]any)
	case "change":
		if fresh {
			s.t.Fatalf("a change marked fresh: %s", load)
		}
		if err := timelinetest.Apply(s.held, item["ops"].([]any)); err != nil {
			s.t.Fatalf("the screen cannot apply %s: %v", load, err)
		}
	default:
		s.t.Fatalf("unknown load %s", load)
	}
	return item
}

func (s *screen) rows() []map[string]any {
	var rows []map[string]any
	for _, r := range s.held["rows"].([]any) {
		rows = append(rows, r.(map[string]any))
	}
	return rows
}

func (s *screen) state() map[string]any { return s.held["state"].(map[string]any) }

// matches checks that what the screen holds is what the log shows now: the rows of the entries after its window's
// start, and the state a fresh window has.
func (s *screen) matches() {
	s.t.Helper()
	fresh := timeline.Source(s.chat, "chat-1", timeline.Harnesses{})
	load, _, err := fresh(context.Background())
	if err != nil {
		s.t.Fatal(err)
	}
	state := decodeLoad(s.t, load)["timeline"].(map[string]any)["state"]
	start, _ := s.held["before"].(float64)
	rows, _ := readPage(s.t, s.chat, timeline.Query{From: int64(start) + 1})
	if !reflect.DeepEqual(s.rows(), rows) || !reflect.DeepEqual(s.state(), state) {
		s.t.Fatalf("the screen holds\n%v\n%v\nthe log shows\n%v\n%v", s.rows(), s.state(), rows, state)
	}
}

func commit(t *testing.T, chat *chatlog.Chat, changes ...chatlog.Change) {
	t.Helper()
	if _, err := chat.Commit(context.Background(), chatlog.Batch{Entries: changes}); err != nil {
		t.Fatal(err)
	}
}

func tags(rows []map[string]any) string {
	var out []string
	for _, r := range rows {
		out = append(out, fmt.Sprint(r["_tag"], ":", r["id"]))
	}
	return strings.Join(out, " ")
}

var you = chatlog.Author{ID: "person:you", Name: "You"}

func user(id, text string, at int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.User{Input: id, Author: you, Text: text, At: at}}
}

func call(id string, tool chatlog.ToolKind, subject string, status chatlog.CallStatus, started int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.Call{Tool: tool, Name: string(tool), Subject: subject, Status: status, Started: started}}
}

func answered(id string, input int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.End{Outcome: chatlog.Answered, Usage: &chatlog.Usage{Input: input, Output: 10}, Context: &chatlog.Context{Used: input, Size: 1000}}}
}

func answeredAt(id string, at int64) chatlog.Add {
	return chatlog.Add{ID: id, Data: chatlog.End{Outcome: chatlog.Answered, At: at}}
}

func TestAStreamedAnswerGrowsByItsNewTextAndTheChatIsWorkingUntilItsEnd(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	if len(s.rows()) != 0 || s.state()["status"] != "idle" {
		t.Fatalf("an empty chat: %v", s.held)
	}

	commit(t, chat, user("u1", "hi", 1000))
	s.pull()
	if got := tags(s.rows()); got != "user:u1" || s.state()["status"] != "working" || s.state()["since"] != 1000.0 {
		t.Fatalf("after the user's words: %s %v", got, s.state())
	}

	commit(t, chat, chatlog.Add{ID: "a2", Data: chatlog.Assistant{Text: "Hel", At: 1100}})
	s.pull()
	commit(t, chat, chatlog.Append{ID: "a2", Text: "lo"})
	load, _, err := s.source(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if want := `[{"_tag":"change","ops":[["a",["rows",1,"text"],"lo"]]}]`; string(load) != want {
		t.Fatalf("the append cost %s, want %s", load, want)
	}
	if err := timelinetest.Apply(s.held, decodeLoad(t, load)["ops"].([]any)); err != nil {
		t.Fatal(err)
	}
	if s.rows()[1]["streaming"] != true {
		t.Fatalf("the newest text of an open run streams: %v", s.rows()[1])
	}

	commit(t, chat, answered("e3", 90))
	s.pull()
	state := s.state()
	if _, streams := s.rows()[1]["streaming"]; streams || state["status"] != "idle" || state["tokens"] != 100.0 || state["context"] != 90.0 {
		t.Fatalf("after the answer: %v %v", s.rows(), state)
	}
	if got := tags(s.rows()); got != "user:u1 assistant:a2 turn:e3" {
		t.Fatalf("an answered run ends in one turn row: %s", got)
	}
	s.matches()
}

func TestEachAnsweredRunEndsInOneTurnRowWithTheSameTimesHoweverItIsRead(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	commit(t, chat, user("u1", "think about it", 1000),
		chatlog.Add{ID: "r2", Data: chatlog.Reasoning{Text: "thinking", At: 1100}},
		chatlog.Add{ID: "a3", Data: chatlog.Assistant{Text: "Halfway there.", At: 1200}},
		chatlog.Add{ID: "a4", Data: chatlog.Assistant{Text: "Done.", At: 3400}},
		answeredAt("e5", 3500))
	s.pull()
	thought := map[string]any{"_tag": "turn", "id": "e5", "entry": 5.0, "at": 3500.0, "ms": 2500.0}
	if got := s.rows()[len(s.rows())-1]; !reflect.DeepEqual(got, thought) {
		t.Fatalf("a run with progress and no calls ends in %v, want %v", got, thought)
	}

	commit(t, chat, chatlog.Place{ID: "k6", Card: chatlog.Card{Module: "notes", Screen: "pinned", Text: "Pinned", At: 4500}})
	s.pull()
	if state := s.state(); state["status"] != "idle" || state["stopTarget"] != nil {
		t.Fatalf("a card placed between runs leaves the chat %v with stop target %v, want it idle with none", state["status"], state["stopTarget"])
	}
	commit(t, chat, user("u7", "now build it", 5000))
	s.pull()
	for i := range timeline.WindowMax + 2 {
		commit(t, chat, call(fmt.Sprint("c", i), chatlog.ToolExecute, "make", chatlog.CallDone, 5001))
		s.pull()
	}
	commit(t, chat, answeredAt("e", 9000))
	s.pull()
	end := 5.0 + 1 + 1 + timeline.WindowMax + 2 + 1
	built := map[string]any{"_tag": "turn", "id": "e", "entry": end, "at": 9000.0, "ms": 4000.0}
	if start, _ := s.held["before"].(float64); start < 7 {
		t.Fatalf("the window starts after entry %v, want it to start inside the second run", start)
	}

	reopened := &screen{t: t, chat: chat, source: timeline.Source(chat, "chat-1", timeline.Harnesses{})}
	reopened.pull()
	paged, _ := readPage(t, chat, timeline.Query{To: int64(end), Limit: 1000})
	for _, read := range []struct {
		name string
		rows []map[string]any
		want []map[string]any
	}{
		{"the screen that watched it", s.rows(), []map[string]any{built}},
		{"a screen that opens now", reopened.rows(), []map[string]any{built}},
		{"a range that starts inside the run", readRows(t, chat, timeline.Query{From: int64(end) - 2, To: int64(end)}), []map[string]any{built}},
		{"the pages", paged, []map[string]any{thought, built}},
	} {
		var turns []map[string]any
		for _, row := range read.rows {
			if row["_tag"] == "turn" {
				turns = append(turns, row)
			}
		}
		if !reflect.DeepEqual(turns, read.want) {
			t.Errorf("%s has the turn rows %v, want %v", read.name, turns, read.want)
		}
	}
	s.matches()
}

func TestAnAnsweredEndWithNoRunBeforeItDrawsNoTurnRow(t *testing.T) {
	chat, s := openChat(t)
	commit(t, chat, chatlog.Add{ID: "n1", Data: chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: &you, At: 1000}}, answeredAt("e2", 2000))
	s.pull()
	if got := tags(s.rows()); got != "notice:n1" {
		t.Fatalf("an end that closes no run draws %s", got)
	}
	s.matches()
}

func TestTheCallsOfARunThatIsOverFoldIntoOneWorkRowThatChatRowsUnfolds(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	commit(t, chat, user("u1", "fix it", 1000),
		call("c2", chatlog.ToolRead, "a.go", chatlog.CallDone, 1100),
		chatlog.Add{ID: "r3", Data: chatlog.Reasoning{Text: "now edit", At: 1200}},
		call("c4", chatlog.ToolEdit, "a.go", chatlog.CallDone, 1300),
		call("c5", chatlog.ToolEdit, "b.go", chatlog.CallRunning, 1400))
	s.pull()
	if got := tags(s.rows()); got != "user:u1 call:c2 reasoning:r3 call:c4 call:c5" {
		t.Fatalf("an open run's calls stay rows: %s", got)
	}
	commit(t, chat, chatlog.Set{ID: "c5", Data: chatlog.Call{Tool: chatlog.ToolEdit, Name: "edit", Subject: "b.go", Status: chatlog.CallDone, Started: 1400, Ended: 1900}},
		chatlog.Add{ID: "a6", Data: chatlog.Assistant{Text: "Fixed.", At: 2000}}, answered("e7", 50))
	s.pull()
	if got := tags(s.rows()); got != "user:u1 work:w2 assistant:a6 turn:e7" {
		t.Fatalf("the run's calls fold: %s", got)
	}
	work := s.rows()[1]
	want := map[string]any{"_tag": "work", "id": "w2", "from": 2.0, "to": 5.0, "calls": map[string]any{"read": 1.0, "edit": 2.0}, "files": 2.0, "ms": 800.0}
	if !reflect.DeepEqual(work, want) {
		t.Fatalf("work row %v, want %v", work, want)
	}
	page := readRows(t, chat, timeline.Query{From: 2, To: 5, Work: "w2"})
	if got := tags(page); got != "call:c2 reasoning:r3 call:c4 call:c5" {
		t.Fatalf("the work row stands for %s", got)
	}
	s.matches()
}

func TestAMessageFoldsTheCallsBeforeItWhileTheRunGoesOnButNeverACallStillRunning(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	waits := chatlog.Call{Tool: chatlog.ToolExecute, Name: "Bash", Subject: "git push", Status: chatlog.CallRunning, Started: 1300}
	commit(t, chat, user("u1", "ship it", 1000),
		call("c2", chatlog.ToolRead, "a.go", chatlog.CallDone, 1100),
		call("c3", chatlog.ToolRead, "b.go", chatlog.CallDone, 1200),
		chatlog.Add{ID: "c4", Data: waits},
		chatlog.Add{ID: "a5", Data: chatlog.Assistant{Text: "Pushing next.", At: 1400}},
		call("c6", chatlog.ToolRead, "c.go", chatlog.CallDone, 1500),
		call("c7", chatlog.ToolRead, "d.go", chatlog.CallDone, 1600))
	s.pull()
	if got := tags(s.rows()); got != "user:u1 work:w2 call:c4 assistant:a5 call:c6 call:c7" {
		t.Fatalf("while a call before the message still runs: %s", got)
	}
	s.matches()
	waits.Status, waits.Ended = chatlog.CallDone, 1700
	commit(t, chat, chatlog.Set{ID: "c4", Data: waits})
	s.pull()
	if got := tags(s.rows()); got != "user:u1 work:w2 assistant:a5 call:c6 call:c7" {
		t.Fatalf("once every call before the message is over: %s", got)
	}
	if got := tags(readRows(t, chat, timeline.Query{From: 2, To: 4, Work: "w2"})); got != "call:c2 call:c3 call:c4" {
		t.Fatalf("the work row stands for %s", got)
	}
	s.matches()
}

func TestACommandItsSubjectCutsIsCarriedInFull(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	script := "cat > a.txt <<'E'\nhello\nE"
	commit(t, chat, user("u1", "write it", 1000),
		call("c2", chatlog.ToolExecute, script, chatlog.CallRunning, 1100),
		call("c3", chatlog.ToolExecute, "make", chatlog.CallRunning, 1200),
		call("c4", chatlog.ToolExecute, strings.Repeat("x", timeline.CommandChars+1), chatlog.CallRunning, 1300))
	s.pull()
	rows := s.rows()
	if got, want := rows[1]["command"], (map[string]any{"text": script}); !reflect.DeepEqual(got, want) || rows[1]["subject"] != "cat > a.txt <<'E'" {
		t.Fatalf("a script shows %v as its command and %v as its subject", got, rows[1]["subject"])
	}
	if got, held := rows[2]["command"]; held {
		t.Fatalf("a command its subject holds whole carries %v again", got)
	}
	if got, want := rows[3]["command"], (map[string]any{"text": strings.Repeat("x", timeline.CommandChars), "truncated": true}); !reflect.DeepEqual(got, want) {
		t.Fatalf("a command past the limit is not cut to it: %v", got)
	}
}

func TestASubagentsCallsStandUnderTheCallThatStartedItWhichChatRowsUnfolds(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	agent := chatlog.Call{Tool: chatlog.ToolAgent, Name: "Agent", Subject: "Read the readme", Status: chatlog.CallRunning, Started: 1100, Task: "task-1"}
	commit(t, chat, user("u1", "ask a subagent", 1000), chatlog.Add{ID: "c2", Data: agent},
		chatlog.Add{ID: "c3", Data: chatlog.Call{Tool: chatlog.ToolRead, Name: "Read", Subject: "README.md", Status: chatlog.CallDone, Started: 1200, Ended: 1250, Parent: "c2"}},
		chatlog.Add{ID: "a4", Data: chatlog.Assistant{Text: "It reads on.", At: 1300}},
		chatlog.Add{ID: "c5", Data: chatlog.Call{Tool: chatlog.ToolExecute, Name: "Bash", Subject: "wc -l README.md", Status: chatlog.CallDone, Started: 1400, Ended: 1450, Parent: "c2"}})
	s.pull()
	if got := tags(s.rows()); got != "user:u1 call:c2 assistant:a4" {
		t.Fatalf("the subagent's calls are rows of their own: %s", got)
	}
	agent.Status, agent.Ended, agent.Output = chatlog.CallDone, 1600, chatlog.Output{Text: "The readme is one line long."}
	commit(t, chat, chatlog.Set{ID: "c2", Data: agent},
		call("c6", chatlog.ToolRead, "notes.txt", chatlog.CallDone, 1700), call("c7", chatlog.ToolRead, "todo.txt", chatlog.CallDone, 1800),
		answered("e8", 50))
	s.pull()
	if got := tags(s.rows()); got != "user:u1 call:c2 assistant:a4 work:w6 turn:e8" {
		t.Fatalf("the call that holds the subagent's calls folds into a work row: %s", got)
	}
	want := map[string]any{"_tag": "call", "id": "c2", "entry": 2.0, "kind": "agent", "name": "Agent", "subject": "Read the readme", "status": "done",
		"output": map[string]any{"text": "The readme is one line long."}, "ms": 500.0, "calls": map[string]any{"read": 1.0, "execute": 1.0}, "to": 5.0}
	if got := s.rows()[1]; !reflect.DeepEqual(got, want) {
		t.Fatalf("the subagent's row %v, want %v", got, want)
	}
	if got := tags(readRows(t, chat, timeline.Query{From: 2, To: 5, Work: "c2"})); got != "call:c3 call:c5" {
		t.Fatalf("the subagent's row stands for %s", got)
	}
	if got := tags(readRows(t, chat, timeline.Query{From: 3, To: 5})); got != "assistant:a4" {
		t.Fatalf("without the call that started the subagent, its calls read as %s, want no rows of their own", got)
	}
	s.matches()
}

func TestTheCallThatStartedASubagentCountsTheSubagentsCallsThatWaitOnAnAnswer(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	agent := chatlog.Call{Tool: chatlog.ToolAgent, Name: "Agent", Subject: "Push the branch", Status: chatlog.CallRunning, Started: 1100, Task: "task-1"}
	push := chatlog.Call{Tool: chatlog.ToolExecute, Name: "Bash", Subject: "git push", Status: chatlog.CallRunning, Started: 1200, Parent: "c2",
		Approval: &chatlog.Approval{State: chatlog.ApprovalWaiting}}
	commit(t, chat, user("u1", "ask a subagent", 1000), chatlog.Add{ID: "c2", Data: agent},
		chatlog.Add{ID: "c3", Data: chatlog.Call{Tool: chatlog.ToolRead, Name: "Read", Subject: "README.md", Status: chatlog.CallDone, Started: 1150, Ended: 1160, Parent: "c2"}},
		chatlog.Add{ID: "c4", Data: push})
	s.pull()
	if got := s.rows()[1]["waiting"]; got != 1.0 {
		t.Fatalf("the subagent's row counts %v waiting calls, want 1: %v", got, s.rows()[1])
	}
	page := readRows(t, chat, timeline.Query{From: 2, To: 4, Work: "c2"})
	if got := page[1]["approval"]; !reflect.DeepEqual(got, map[string]any{"state": "waiting", "command": "git push"}) {
		t.Fatalf("the held call's approval %v", got)
	}
	push.Approval = &chatlog.Approval{State: chatlog.ApprovalAllowed, Choice: chatlog.ChoiceNow}
	commit(t, chat, chatlog.Set{ID: "c4", Data: push})
	s.pull()
	if got, ok := s.rows()[1]["waiting"]; ok {
		t.Fatalf("an answered call still counts as waiting: %v", got)
	}
	s.matches()
}

func TestACallThatWaitsOnAnAnswerShowsOnceTheCallThatMadeItHasLeftTheWindow(t *testing.T) {
	chat, s := openChat(t)
	commit(t, chat, user("u1", "look at everything", 1000), call("c2", chatlog.ToolExecute, "a program", chatlog.CallRunning, 1100))
	for i := range timeline.WindowMin {
		commit(t, chat, chatlog.Add{ID: fmt.Sprint("r", i), Data: chatlog.Call{Tool: chatlog.ToolRead, Name: "read", Status: chatlog.CallDone, Started: 1200, Parent: "c2"}})
	}
	push := chatlog.Call{Tool: chatlog.ToolExecute, Name: "bash", Subject: "git push", Status: chatlog.CallRunning, Started: 1300, Parent: "c2",
		Approval: &chatlog.Approval{State: chatlog.ApprovalWaiting}}
	commit(t, chat, chatlog.Add{ID: "push", Data: push})
	s.pull()
	if got := tags(s.rows()); got != "call:push" {
		t.Fatalf("a window that starts after the program shows %q, want the call that waits", got)
	}
	s.matches()
	push.Approval = &chatlog.Approval{State: chatlog.ApprovalAllowed, Choice: chatlog.ChoiceNow}
	commit(t, chat, chatlog.Set{ID: "push", Data: push})
	s.pull()
	if got := tags(s.rows()); got != "" {
		t.Fatalf("once it is answered the window shows %q beside the program's own calls, want none of them", got)
	}
}

func TestACallThatARunsEndLeftRunningReadsInterruptedAndACutShortRunSaysSo(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	commit(t, chat, user("u1", "build", 1000), call("c2", chatlog.ToolExecute, "make", chatlog.CallRunning, 1100))
	s.pull()
	commit(t, chat, chatlog.Add{ID: "e3", Data: chatlog.End{Outcome: chatlog.CutShort, Calls: []string{"c2"}, At: 1500}})
	s.pull()
	rows := s.rows()
	if rows[1]["status"] != "interrupted" {
		t.Fatalf("the call: %v", rows[1])
	}
	end := map[string]any{"_tag": "end", "id": "e3", "entry": 3.0, "outcome": "cut_short", "message": "the agent stopped before it answered", "at": 1500.0, "ms": 500.0}
	if !reflect.DeepEqual(rows[2], end) {
		t.Fatalf("end row %v, want %v", rows[2], end)
	}
	s.matches()
}

func TestARunAUsageLimitStoppedNamesTheLimitAndWhenItResets(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	commit(t, chat, user("u1", "go on", 1000), chatlog.Add{ID: "e2", Data: chatlog.End{Outcome: chatlog.Failed, Message: "Claude Code ended the run: Usage limit reached",
		Reason: chatlog.ReasonRateLimited, RateLimit: &chatlog.RateLimit{Name: "Five-hour limit", ResetsAt: 4102444800}, At: 1500}})
	s.pull()
	want := map[string]any{"_tag": "end", "id": "e2", "entry": 2.0, "outcome": "failed", "message": "Claude Code ended the run: Usage limit reached",
		"reason": "rate_limited", "rateLimit": map[string]any{"name": "Five-hour limit", "resetsAt": 4102444800.0}, "at": 1500.0, "ms": 500.0}
	if got := s.rows()[1]; !reflect.DeepEqual(got, want) {
		t.Fatalf("end row %v, want %v", got, want)
	}
	s.matches()
}

func TestARowCarriesTheEndOfACommandAndTheStartOfADiff(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	var out strings.Builder
	for i := range 2000 {
		fmt.Fprintf(&out, "line %d\n", i)
	}
	var patch []string
	for i := range 300 {
		patch = append(patch, fmt.Sprintf("+added %d", i))
	}
	commit(t, chat, user("u1", "go", 1),
		chatlog.Add{ID: "c2", Data: chatlog.Call{Tool: chatlog.ToolExecute, Name: "Bash", Subject: "seq 2000\nand more", Title: "Count", Status: chatlog.CallDone, Output: chatlog.Output{Text: out.String()}, Started: 2, Ended: 5}},
		chatlog.Add{ID: "c3", Data: chatlog.Call{Tool: chatlog.ToolEdit, Name: "Write", Subject: "big.go", Status: chatlog.CallDone, Diff: &chatlog.Diff{Added: 300, Patch: strings.Join(patch, "\n")}, Output: chatlog.Output{Text: "wrote it"}, Started: 6}})
	s.pull()
	command, edit := s.rows()[1], s.rows()[2]
	output := command["output"].(map[string]any)
	text := output["text"].(string)
	if output["truncated"] != true || len(text) > timeline.OutputChars(chatlog.ToolExecute) || !strings.HasSuffix(text, "line 1999") || !strings.HasPrefix(text, "line ") {
		t.Fatalf("a command's output is its last whole lines: %d bytes, %q…", len(text), text[:20])
	}
	if command["subject"] != "seq 2000" || command["summary"] != "Count" || command["ms"] != 3.0 {
		t.Fatalf("the command's row: %v", command)
	}
	diff := edit["diff"].(map[string]any)
	if lines := strings.Count(diff["patch"].(string), "\n") + 1; lines != timeline.DiffLines || diff["truncated"] != true || diff["added"] != 300.0 {
		t.Fatalf("the edit's diff: %d lines, %v", lines, diff["truncated"])
	}
	if _, shown := edit["output"]; shown {
		t.Fatalf("an edit shows its diff, not its output: %v", edit["output"])
	}
}

func TestAnInputTheChatHoldsWaitsInItsInbox(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	in := chatlog.Input{ID: "in-1", Author: you, Text: "also this", Turn: harness.Steer}
	if _, err := chat.Commit(context.Background(), chatlog.Batch{Inputs: []chatlog.InputChange{chatlog.Take{Input: in}}}); err != nil {
		t.Fatal(err)
	}
	waits := func(steer bool) []any {
		return []any{map[string]any{"input": "in-1", "author": map[string]any{"id": "person:you", "name": "You"}, "text": "also this", "steer": steer}}
	}
	s.pull()
	if want := waits(false); !reflect.DeepEqual(s.state()["inbox"], want) {
		t.Fatalf("with no run to join the inbox is %v, want %v", s.state()["inbox"], want)
	}
	commit(t, chat, user("u1", "go", 1))
	s.pull()
	if want := waits(true); !reflect.DeepEqual(s.state()["inbox"], want) {
		t.Fatalf("while a run works the inbox is %v, want %v", s.state()["inbox"], want)
	}
	if _, err := chat.Commit(context.Background(), chatlog.Batch{Inputs: []chatlog.InputChange{chatlog.Move{ID: "in-1", To: chatlog.InputSent}}, Entries: []chatlog.Change{user("in-1", "also this", 5)}}); err != nil {
		t.Fatal(err)
	}
	s.pull()
	if _, waits := s.state()["inbox"]; waits {
		t.Fatalf("a sent input left the inbox: %v", s.state())
	}
	s.matches()
}

func TestTheWindowLetsItsOldestEntriesGoAndChatRowsReadsThemBackByRun(t *testing.T) {
	chat, s := openChat(t)
	s.pull()
	seq := 0
	for run := range 40 {
		seq++
		u := fmt.Sprintf("u%d", seq)
		seq++
		a := fmt.Sprintf("a%d", seq)
		seq++
		commit(t, chat, user(u, fmt.Sprint("question ", run), int64(seq)), chatlog.Add{ID: a, Data: chatlog.Assistant{Text: "answer", At: int64(seq)}}, answered(fmt.Sprintf("e%d", seq), 5))
		s.pull()
	}
	before := int64(s.held["before"].(float64))
	if seq <= timeline.WindowMax || before == 0 || len(s.rows()) > timeline.WindowMax {
		t.Fatalf("after %d entries the window starts after %d and holds %d rows", seq, before, len(s.rows()))
	}
	s.matches()
	if s.state()["tokens"] != 600.0 {
		t.Fatalf("tokens count every run, also those before the window: %v", s.state()["tokens"])
	}

	entryRow := func(seq int64) string {
		return fmt.Sprintf([]string{"turn:e%d", "user:u%d", "assistant:a%d"}[seq%3], seq)
	}
	page, older := readPage(t, chat, timeline.Query{To: before, Limit: 5})
	var want []string
	for seq := older + 1; seq <= before; seq++ {
		want = append(want, entryRow(seq))
	}
	if got := tags(page); older%3 != 0 || len(page) < 5 || got != strings.Join(want, " ") {
		t.Fatalf("the rows before the window, from the run after end %d: %s", older, got)
	}
	all, oldest := readPage(t, chat, timeline.Query{To: before, Limit: 1000})
	if oldest != 0 || tags(all[:2]) != "user:u1 assistant:a2" || tags(all[len(all)-len(page):]) != tags(page) {
		t.Fatalf("reading back to the first run: %d rows, before %d", len(all), oldest)
	}
}

func TestAFreshScreenCountsTheRunsBeforeItsWindowAndARunThatOpenedBeforeIt(t *testing.T) {
	chat, s := openChat(t)
	for run := range 3 {
		commit(t, chat, user(fmt.Sprint("u", run), "go", int64(1000+run)), answered(fmt.Sprint("e", run), int64(100*(run+1))))
	}
	commit(t, chat, user("open", "go on", 5000))
	for i := range timeline.WindowMin + 2 {
		commit(t, chat, chatlog.Add{ID: fmt.Sprint("r", i), Data: chatlog.Reasoning{Text: "thinking", At: 5001}})
	}

	timeline := s.pull()["timeline"].(map[string]any)
	state := timeline["state"].(map[string]any)
	if want := map[string]any{"conversation": "chat-1", "entry": 7.0}; !reflect.DeepEqual(state["stopTarget"], want) {
		t.Fatalf("a window that starts inside the open run names %v to stop, want the run's first entry %v", state["stopTarget"], want)
	}
	if timeline["before"] == 0.0 || state["status"] != "working" || state["since"] != 5000.0 || state["tokens"] != 630.0 || state["context"] != 300.0 {
		t.Fatalf("a fresh screen whose window starts inside the open run has state %v, want working since 5000 with 630 tokens and the newest context 300", state)
	}
}

func TestRowsBeforeTheWindowOfARunThatGoesOnDoNotStream(t *testing.T) {
	chat, s := openChat(t)
	commit(t, chat, user("u1", "go", 1000))
	for i := range timeline.WindowMin + 2 {
		commit(t, chat, chatlog.Add{ID: fmt.Sprint("r", i), Data: chatlog.Reasoning{Text: "thinking", At: 1001}})
	}
	before := int64(s.pull()["timeline"].(map[string]any)["before"].(float64))
	if before == 0 {
		t.Fatal("the window holds the whole run, want it to start inside it")
	}

	for _, q := range []timeline.Query{{To: before}, {From: 1, To: before}} {
		for _, row := range readRows(t, chat, q) {
			if _, streams := row["streaming"]; streams {
				t.Errorf("%+v read %v as streaming, a row before the window the screen never updates", q, row)
			}
		}
	}
	if newest := s.rows()[len(s.rows())-1]; newest["streaming"] != true {
		t.Errorf("the newest thought of the run that goes on: %v, want it streaming", newest)
	}
}

func TestSlashCommandsProjectIntoStateQuietlyAndSurviveWindowTruncation(t *testing.T) {
	chat, s := openChat(t)
	s.pull()

	if _, err := chat.Commit(context.Background(), chatlog.Batch{
		Desired: &chatlog.Desired{Harness: "claude", Model: "opus"},
		Entries: []chatlog.Change{
			chatlog.Add{
				ID: "cmds/1",
				Data: chatlog.Notice{
					Event: chatlog.NoticeCommands,
					Commands: &chatlog.SlashCommands{
						Harness: "claude",
						Items: []chatlog.SlashCommand{
							{Name: "compact", Kind: protocol.ChatSlashCommandKindCommand, Description: "Summarize the conversation", Hint: "<instructions>"},
							{Name: "clear", Description: "Start fresh"},
						},
					},
					At: 1000,
				},
			},
		},
	}); err != nil {
		t.Fatal(err)
	}
	s.pull()
	if len(s.rows()) != 0 {
		t.Fatalf("commands notice stays quiet, got rows %v", s.rows())
	}
	if s.state()["status"] != "idle" {
		t.Fatalf("commands notice leaves chat idle, got %v", s.state())
	}
	want := []any{
		map[string]any{"name": "compact", "kind": "command", "description": "Summarize the conversation", "hint": "<instructions>"},
		map[string]any{"name": "clear", "description": "Start fresh"},
	}
	if !reflect.DeepEqual(s.state()["commands"], want) {
		t.Fatalf("state commands = %#v, want %#v", s.state()["commands"], want)
	}

	for i := range timeline.WindowMin + 2 {
		commit(t, chat, user(fmt.Sprint("u", i), "hi", int64(2000+i)), answered(fmt.Sprint("e", i), 10))
	}
	s.pull()
	if !reflect.DeepEqual(s.state()["commands"], want) {
		t.Fatalf("state commands after truncation = %#v, want %#v", s.state()["commands"], want)
	}

	// Switching harness clears the prior harness's commands and ignores late updates from it.
	if _, err := chat.Commit(context.Background(), chatlog.Batch{
		Desired: &chatlog.Desired{Harness: "codex", Model: "gpt-5"},
		Entries: []chatlog.Change{
			chatlog.Add{
				ID: "cmds/late-claude",
				Data: chatlog.Notice{
					Event: chatlog.NoticeCommands,
					Commands: &chatlog.SlashCommands{
						Harness: "claude",
						Items:   []chatlog.SlashCommand{{Name: "insights", Description: "Claude-only"}},
					},
					At: 5001,
				},
			},
		},
	}); err != nil {
		t.Fatal(err)
	}
	s.pull()
	if got := s.state()["commands"]; got != nil {
		t.Fatalf("stale commands survived harness switch: %#v, want nil", got)
	}

	commit(t, chat, chatlog.Add{
		ID: "cmds/codex",
		Data: chatlog.Notice{
			Event: chatlog.NoticeCommands,
			Commands: &chatlog.SlashCommands{
				Harness: "codex",
				Items:   []chatlog.SlashCommand{{Name: "review", Description: "Codex review"}},
			},
			At: 5002,
		},
	})
	s.pull()
	wantCodex := []any{map[string]any{"name": "review", "description": "Codex review"}}
	if !reflect.DeepEqual(s.state()["commands"], wantCodex) {
		t.Fatalf("codex commands = %#v, want %#v", s.state()["commands"], wantCodex)
	}
	s.matches()
}

func readPage(t *testing.T, chat *chatlog.Chat, q timeline.Query) ([]map[string]any, int64) {
	t.Helper()
	page, err := timeline.ReadRows(context.Background(), chat, q)
	if err != nil {
		t.Fatal(err)
	}
	raw, err := json.Marshal(page)
	if err != nil {
		t.Fatal(err)
	}
	var decoded struct {
		Rows   []map[string]any
		Before int64
	}
	if err := json.Unmarshal(raw, &decoded); err != nil {
		t.Fatal(err)
	}
	return decoded.Rows, decoded.Before
}

func readRows(t *testing.T, chat *chatlog.Chat, q timeline.Query) []map[string]any {
	rows, _ := readPage(t, chat, q)
	return rows
}

func TestALongRunThatAttnStartedHidesUntilItsFirstWordAndThenShowsLikeAnyOther(t *testing.T) {
	chat, s := openChat(t)
	commit(t, chat, user("u1", "hello", 1), chatlog.Add{ID: "a1", Data: chatlog.Assistant{Text: "hi"}}, answeredAt("e1", 2))
	s.pull()
	before := tags(s.rows())
	commit(t, chat, chatlog.Add{ID: "n1", Data: chatlog.Attn{Input: "n1", From: protocol.ChatFrom{Kind: protocol.ChatFromKindAttn, Name: "attn"}, Text: "check the build", At: 3}})
	s.pull()
	for i := range timeline.WindowMax + 2 {
		commit(t, chat, call(fmt.Sprint("c", i), chatlog.ToolRead, "go.mod", chatlog.CallRunning, int64(4+i)))
	}
	if got := tags(s.rows()); got != before {
		t.Fatalf("a run that has said nothing shows %q, want %q", got, before)
	}
	commit(t, chat, chatlog.Add{ID: "a2", Data: chatlog.Assistant{Text: "NO"}})
	commit(t, chat, chatlog.Append{ID: "a2", Text: "PE, it is red"})
	s.pull()
	if got := tags(s.rows()); !strings.HasSuffix(got, "assistant:a2") {
		t.Fatalf("after its first word the run shows %q, want the word last", got)
	}
	commit(t, chat, answeredAt("e2", 200))
	s.pull()
	s.matches()
	all, _ := readPage(t, chat, timeline.Query{From: 1})
	if got := tags(all); !strings.Contains(got, "attn:n1") {
		t.Fatalf("the chat's rows are %q, want the line of what attn handed it", got)
	}
}

func TestAHeldRunThePersonContinuedShowsAtOnceButForItsWordsUntilItEnds(t *testing.T) {
	for name, hides := range map[string]bool{"told": false, "hidden": true} {
		t.Run(name, func(t *testing.T) {
			chat, s := openChat(t)
			commit(t, chat, chatlog.Add{ID: "c", Data: chatlog.Notice{Event: chatlog.NoticeContinued, ByAttn: true, At: 1}})
			s.pull()
			commit(t, chat,
				chatlog.Add{ID: "n1", Data: chatlog.Attn{Input: "n1", Held: true, From: protocol.ChatFrom{Kind: protocol.ChatFromKindAttn, Name: "attn"}, Text: "check the build", At: 1}},
				call("k1", chatlog.ToolRead, "go.mod", chatlog.CallRunning, 2),
				chatlog.Add{ID: "a1", Data: chatlog.Assistant{Text: "The build "}})
			s.pull()
			s.matches()
			if got := tags(s.rows()); !strings.Contains(got, "attn:n1") || !strings.Contains(got, "k1") || strings.Contains(got, "assistant:a1") {
				t.Fatalf("the continued run shows %q while it works, want all but its words", got)
			}
			for _, q := range []timeline.Query{{}, {From: 1}} {
				if rows, _ := readPage(t, chat, q); strings.Contains(tags(rows), "assistant:a1") {
					t.Fatalf("a page of the continued run holds %q while it works, want none of its words", tags(rows))
				}
			}
			if hides {
				commit(t, chat, chatlog.Note{Notice: chatlog.Notice{Event: chatlog.NoticeHidden, At: 2}})
			}
			commit(t, chat, chatlog.Append{ID: "a1", Text: "is red"}, answeredAt("e1", 3))
			s.pull()
			s.matches()
			if got := tags(s.rows()); strings.Contains(got, "attn:n1") == hides || strings.Contains(got, "assistant:a1") == hides {
				t.Fatalf("after it ended the continued run shows %q, want its words: %v", got, !hides)
			}
		})
	}
}
