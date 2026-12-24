package timeline_test

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/timeline"
	"github.com/victorarias/attn/internal/timeline/timelinetest"
)

var update = flag.Bool("update", false, "rewrite the app's corpus of changes Go made, go-changes.json")

const (
	recordedRuns = "../../native/crates/attn-app/tests/fixtures/chat/link-lab-runs.json"
	goChanges    = "../../native/crates/attn-app/tests/fixtures/chat/go-changes.json"
	// lagCommits is how many commits a lagging screen lets pass between two loads.
	lagCommits = 5
)

// corpusRun is one screen's courier as Go made it: its first timeline, then each change, ending at end.
type corpusRun struct {
	ID      string            `json:"id"`
	First   json.RawMessage   `json:"first"`
	Changes []json.RawMessage `json:"changes"`
	End     json.RawMessage   `json:"end"`
}

// TestTheAppsCorpusIsWhatGoMakesNow keeps go-changes.json, which the app's wire test applies with Chat::apply, the
// changes that this package's Diff and Source make: from each of the recorded chat runs, read by a screen that takes
// every change and by one that lags, and from a chat the projector draws from a log.
func TestTheAppsCorpusIsWhatGoMakesNow(t *testing.T) {
	var corpus struct {
		Source string      `json:"source"`
		Runs   []corpusRun `json:"runs"`
	}
	corpus.Source = "go test ./internal/timeline -run TestTheAppsCorpusIsWhatGoMakesNow -update"
	for _, steps := range recordedTimelines(t) {
		for _, lag := range []int{1, lagCommits} {
			corpus.Runs = append(corpus.Runs, diffed(t, fmt.Sprintf("%s every %d", steps.id, lag), steps.timelines, lag))
		}
	}
	for _, lag := range []int{1, lagCommits} {
		corpus.Runs = append(corpus.Runs, projected(t, fmt.Sprintf("projected every %d", lag), lag))
	}
	var made bytes.Buffer
	enc := json.NewEncoder(&made)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(corpus); err != nil {
		t.Fatal(err)
	}
	if *update {
		if err := os.WriteFile(goChanges, made.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	held, err := os.ReadFile(goChanges)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(held, made.Bytes()) {
		t.Fatalf("%s is not what Go makes now; rerun with -update and run the app's wire test", filepath.Base(goChanges))
	}
}

type recorded struct {
	id        string
	timelines []timeline.Timeline
}

// recordedTimelines replays each recorded run's changes to the timeline after each one.
func recordedTimelines(t *testing.T) []recorded {
	raw, err := os.ReadFile(recordedRuns)
	if err != nil {
		t.Fatal(err)
	}
	var runs struct {
		Runs []struct {
			ID      string         `json:"id"`
			First   map[string]any `json:"first"`
			Changes [][]any        `json:"changes"`
		} `json:"runs"`
	}
	if err := json.Unmarshal(raw, &runs); err != nil {
		t.Fatal(err)
	}
	var out []recorded
	for _, run := range runs.Runs {
		held := run.First
		steps := []timeline.Timeline{fromPlain(t, held)}
		for _, ops := range run.Changes {
			if err := timelinetest.Apply(held, ops); err != nil {
				t.Fatalf("%s: %v", run.ID, err)
			}
			steps = append(steps, fromPlain(t, held))
		}
		out = append(out, recorded{id: run.ID, timelines: steps})
	}
	return out
}

func fromPlain(t *testing.T, held map[string]any) timeline.Timeline {
	var tl timeline.Timeline
	tl.Conversation, _ = held["conversation"].(string)
	if before, ok := held["before"].(float64); ok {
		tl.Before = int64(before)
	}
	for _, r := range held["rows"].([]any) {
		raw, err := json.Marshal(r)
		if err != nil {
			t.Fatal(err)
		}
		tl.Rows = append(tl.Rows, timeline.Row{ID: r.(map[string]any)["id"].(string), JSON: raw})
	}
	raw, _ := json.Marshal(held["state"])
	if err := json.Unmarshal(raw, &tl.State); err != nil {
		t.Fatal(err)
	}
	return tl
}

func diffed(t *testing.T, id string, steps []timeline.Timeline, lag int) corpusRun {
	run := corpusRun{ID: id, First: mustJSON(t, steps[0])}
	held := steps[0]
	for i := lag; ; i += lag {
		i = min(i, len(steps)-1)
		if ops := timeline.Diff(held, steps[i]); len(ops) > 0 {
			run.Changes = append(run.Changes, mustJSON(t, ops))
		}
		held = steps[i]
		if i == len(steps)-1 {
			break
		}
	}
	run.End = mustJSON(t, held)
	return run
}

// projected is a screen's courier over a chat the test writes: runs that stream an answer, call tools, think, and
// end, past the window's size, read by a screen that pulls after every lag commits.
func projected(t *testing.T, id string, lag int) corpusRun {
	chat, s := openChat(t)
	run := corpusRun{ID: id}
	load := func() {
		item := s.pull()
		if item["_tag"] == "timeline" {
			run.First = mustJSON(t, item["timeline"])
			return
		}
		run.Changes = append(run.Changes, mustJSON(t, item["ops"]))
	}
	load()
	commits := 0
	step := func(changes ...chatlog.Change) {
		commit(t, chat, changes...)
		if commits++; commits%lag == 0 {
			load()
		}
	}
	at := int64(1_795_989_762_000)
	for r := range 16 {
		p := func(name string) string { return fmt.Sprintf("%s%d", name, r) }
		at += 1000
		step(user(p("u"), fmt.Sprintf("Run %d: read, fix and test.", r), at))
		step(chatlog.Add{ID: p("r"), Data: chatlog.Reasoning{Text: "Let me look", At: at + 10}})
		step(chatlog.Append{ID: p("r"), Text: " at the files first."})
		for c := range 3 {
			id := fmt.Sprintf("c%d.%d", r, c)
			step(call(id, []chatlog.ToolKind{chatlog.ToolRead, chatlog.ToolEdit, chatlog.ToolExecute}[c], fmt.Sprintf("src/mod%02d.ts", c), chatlog.CallRunning, at+100*int64(c+1)))
			step(chatlog.Append{ID: id, Text: strings.Repeat(fmt.Sprintf("output of %s\n", id), 3)})
			step(chatlog.Set{ID: id, Data: chatlog.Call{Tool: chatlog.ToolRead, Name: "read", Subject: fmt.Sprintf("src/mod%02d.ts", c), Status: chatlog.CallDone, Output: chatlog.Output{Text: "done"}, Started: at + 100*int64(c+1), Ended: at + 100*int64(c+1) + 40}})
		}
		step(chatlog.Add{ID: p("a"), Data: chatlog.Assistant{Text: "The total", At: at + 500}})
		for _, more := range []string{" skipped", " the first", " value; I fixed it."} {
			step(chatlog.Append{ID: p("a"), Text: more})
		}
		if r%4 == 3 {
			step(chatlog.Add{ID: p("e"), Data: chatlog.End{Outcome: chatlog.Interrupted, At: at + 600}}, chatlog.Add{ID: p("n"), Data: chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: &you, RequestID: p("stop"), At: at + 600}})
			continue
		}
		step(answered(p("e"), 100))
		rang := func(id string, held bool) chatlog.Add {
			from := protocol.ChatFrom{Kind: protocol.ChatFromKindSession, ID: protocol.Ptr("s1"), Name: "Lead", Session: protocol.Ptr(protocol.SessionID("s1"))}
			return chatlog.Add{ID: id, Data: chatlog.Attn{Input: id, Held: held, From: from, Text: "You have mail.", At: at + 700}}
		}
		step(rang(p("quiet"), false))
		commit(t, chat, call(p("read"), chatlog.ToolRead, "mail", chatlog.CallDone, at+710), chatlog.Add{ID: p("nothing"), Data: chatlog.Assistant{Text: "\n", At: at + 720}})
		step(chatlog.Add{ID: p("quiet-end"), Data: chatlog.End{Outcome: chatlog.Answered, At: at + 730}})
		step(rang(p("rang"), false))
		step(chatlog.Add{ID: p("told"), Data: chatlog.Assistant{Text: "The build is green.", At: at + 740}})
		step(answeredAt(p("told-end"), at+750))
		step(rang(p("held"), true))
		commit(t, chat, chatlog.Add{ID: p("held-words"), Data: chatlog.Assistant{Text: "The build is red.", At: at + 760}})
		if r%2 == 0 {
			commit(t, chat, chatlog.Note{Notice: chatlog.Notice{Event: chatlog.NoticeHidden, At: at + 765}})
		}
		step(answeredAt(p("held-end"), at+770))
	}
	if commits%lag != 0 {
		load()
	}
	s.matches()
	run.End = mustJSON(t, s.held)
	return run
}

func mustJSON(t *testing.T, v any) json.RawMessage {
	var out bytes.Buffer
	enc := json.NewEncoder(&out)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		t.Fatal(err)
	}
	return json.RawMessage(bytes.TrimSpace(out.Bytes()))
}
