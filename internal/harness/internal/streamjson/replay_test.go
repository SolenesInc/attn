package streamjson_test

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/stepclock"
)

const otherHarness = harness.ID("codex")

func attnChatRecordings(t *testing.T) []corpus.Entry {
	t.Helper()
	var entries []corpus.Entry
	for _, e := range corpus.Load(t) {
		if strings.HasPrefix(e.Name, "attn-chat/") && e.Recording != nil {
			entries = append(entries, e)
		}
	}
	if len(entries) == 0 {
		t.Fatal("the corpus has no attn-chat recordings")
	}
	return entries
}

func corpusDir(t *testing.T) string {
	t.Helper()
	dir, err := filepath.Abs("../../../sdkparity/corpus")
	if err != nil {
		t.Fatal(err)
	}
	return dir
}

type queryOptions struct {
	Resume       string `json:"resume"`
	Model        string `json:"model"`
	Effort       string `json:"effort"`
	SystemPrompt struct {
		Append string `json:"append"`
	} `json:"systemPrompt"`
}

func optionsOf(t *testing.T, q sdkparity.QuerySpec) queryOptions {
	t.Helper()
	var o queryOptions
	if err := json.Unmarshal(q.Options, &o); err != nil {
		t.Fatal(err)
	}
	return o
}

func standFor(t *testing.T, e corpus.Entry) stand {
	dir := corpusDir(t)
	return stand{scenario: filepath.Join(dir, "scenarios", e.Name+".json"), recording: filepath.Join(dir, "recordings", e.Name)}
}

// replay is a scenario's run of attn's chat: what the scenario sends, interrupts and ends is what a person and attn
// do to the chat, each after the chat has read what the scenario awaited.
type replay struct {
	w        *world
	e        corpus.Entry
	catchUps map[string]string
	inputs   int
	cut      bool
	released int
}

func newReplay(t *testing.T, e corpus.Entry, cut bool) *replay {
	t.Helper()
	first := optionsOf(t, e.Scenario.Queries[0])
	s := standFor(t, e)
	s.gated = cut
	r := &replay{w: newWorld(t, s, first.SystemPrompt.Append), e: e, catchUps: map[string]string{}, cut: cut}
	ctx := context.Background()
	if first.Resume != "" && !strings.HasPrefix(first.Resume, "$") {
		if _, err := r.w.chat().Commit(ctx, chatlog.Batch{AgentSession: first.Resume}); err != nil {
			t.Fatal(err)
		}
	}
	if composes(*e.Recording) {
		r.switchedFromAnotherHarness()
	}
	r.w.start()
	if _, err := r.w.h.Model(ctx, session, first.Model, first.Effort); err != nil {
		t.Fatal(err)
	}
	return r
}

func composes(rec sdkparity.Recording) bool {
	for proc := range len(rec.Spawns) {
		for _, u := range usersOf(rec, proc) {
			if u.ClientComposed {
				return true
			}
		}
	}
	return false
}

// switchedFromAnotherHarness gives the chat a history under another harness that hands it to Claude, so Claude owes
// a catch-up.
func (r *replay) switchedFromAnotherHarness() {
	t, ctx, log := r.w.t, context.Background(), r.w.chat()
	if _, held, err := log.Hold(ctx, otherHarness); err != nil || !held {
		t.Fatalf("hold the chat for %s: held %v, %v", otherHarness, held, err)
	}
	you := chatlog.Author{ID: "you", Name: "you"}
	if _, err := log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{
		chatlog.Add{ID: "other/u", Data: chatlog.User{Input: "other", Author: you, Text: "draft the release notes"}},
		chatlog.Add{ID: "other/a", Data: chatlog.Assistant{Text: "The release notes are drafted."}},
		chatlog.Add{ID: "other/end", Data: chatlog.End{Outcome: chatlog.Answered, Harness: string(otherHarness)}},
	}}); err != nil {
		t.Fatal(err)
	}
	if _, err := log.Commit(ctx, chatlog.Batch{Leaving: &harness.Choice{Harness: claudeChat.ID()}}); err != nil {
		t.Fatal(err)
	}
}

func (r *replay) run() {
	w, rec, ctx := r.w, *r.e.Recording, context.Background()
	t := w.t
	prior := ""
	for proc, q := range r.e.Scenario.Queries {
		outs, users := outsOf(rec, proc), usersOf(rec, proc)
		need, sent, awaited := 0, 0, map[string]int{}
		r.released = 0
		for _, step := range q.Steps {
			switch {
			case step.Send != nil:
				u := userLine{}
				u.Message.Content = step.Send.Text
				if sent < len(users) {
					u = users[sent]
				}
				r.send(u)
				sent++
			case step.Await != "":
				awaited[step.Await]++
				at := nth(outs, step.Await, awaited[step.Await])
				if at < 0 {
					t.Fatalf("process %d awaits %s %d times, which the recording never writes", proc, step.Await, awaited[step.Await])
				}
				need = max(need, at+1)
				lines := need
				r.release(lines, prior)
				w.until(fmt.Sprintf("it wrote %s, line %d of process %d", step.Await, lines, proc), prior, func(j journalRead) bool {
					return j.written >= lines
				})
			case step.Call == "interrupt":
				if err := w.h.Interrupt(ctx, session, fmt.Sprint("stop/", proc)); err != nil {
					t.Fatal(err)
				}
			case step.End == sdkparity.EndInput:
				r.release(len(outs), prior)
				if hasStdinEnd(rec, proc) {
					w.fireIdle()
				}
				head := w.until("the agent exits", prior, func(j journalRead) bool { return j.exited })
				prior = head.Journal.Host
			}
		}
	}
}

// nth is where the recording writes the nth line an await of kind matches, the way the reference met its awaits in
// the order the CLI wrote its lines.
func nth(outs []sdkparity.WireEvent, await string, n int) int {
	for i, e := range outs {
		if kindMatches(await, sdkparity.FrameKind(e.Line)) {
			if n--; n == 0 {
				return i
			}
		}
	}
	return -1
}

// release lets the gated stand-in write its lines up to the nth, and after each one the chat has read, brings up a new
// chat harness from what the one before committed, as a daemon restarted at that line would.
func (r *replay) release(n int, prior string) {
	if !r.cut {
		return
	}
	w := r.w
	for r.released < n {
		if _, err := w.gate.Write([]byte{1}); err != nil {
			w.t.Fatal(err)
		}
		r.released++
		line := r.released
		w.until(fmt.Sprintf("it wrote line %d", line), prior, func(j journalRead) bool { return j.written >= line })
		w.start()
	}
}

func (w *world) fireIdle() {
	w.t.Helper()
	if !w.clock.AwaitArmed(context.Background(), harness.ChatIdleTimer) {
		w.t.Fatal("the chat never armed its idle stop")
	}
	w.clock.Fire(harness.ChatIdleTimer)
}

var _ stepclock.Name = harness.ChatIdleTimer

func (r *replay) send(u userLine) {
	w := r.w
	r.inputs++
	id := fmt.Sprint("input-", r.inputs)
	if !u.ClientComposed {
		w.deliver(id, u.Message.Content, harness.VoiceUser)
		return
	}
	cut := strings.LastIndex(u.Message.Content, "\n\n")
	if cut < 0 {
		w.t.Fatalf("a composed prompt %q has no catch-up before its text", u.Message.Content)
	}
	head := w.head()
	if head.Owed == nil {
		w.t.Fatal("the chat owes Claude no catch-up")
	}
	told, err := chat.CatchUp(context.Background(), w.chat(), *head.Owed, true)
	if err != nil {
		w.t.Fatal(err)
	}
	r.catchUps[told] = u.Message.Content[:cut]
	w.deliver(id, u.Message.Content[cut+2:], harness.VoiceAttn)
}

// worldText puts the scenario's stand-in back where attn's chat put what its own world renders: the catch-up attn
// tells from its own log.
func (r *replay) worldText(got sdkparity.Recording) sdkparity.Recording {
	for i, e := range got.Wire {
		if e.Dir != sdkparity.DirIn || sdkparity.FrameKind(e.Line) != "user" {
			continue
		}
		var line map[string]any
		dec := json.NewDecoder(bytes.NewReader(e.Line))
		dec.UseNumber()
		if dec.Decode(&line) != nil {
			continue
		}
		message, _ := line["message"].(map[string]any)
		content, _ := message["content"].(string)
		for told, standIn := range r.catchUps {
			if rest, ok := strings.CutPrefix(content, told); ok {
				message["content"] = standIn + rest
				var buf bytes.Buffer
				enc := json.NewEncoder(&buf)
				enc.SetEscapeHTML(false)
				if enc.Encode(line) == nil {
					got.Wire[i].Line = bytes.TrimSuffix(buf.Bytes(), []byte("\n"))
				}
			}
		}
	}
	return got
}

// runs is how each recording's runs read in the chat: its prompts, its interrupts and resets, and how each run ended.
var runs = map[string][]string{
	"attn-chat/background-command":    {"user start the build in the background", "end answered completed", "end answered completed"},
	"attn-chat/catch-up":              {"user Continue.", "end answered completed"},
	"attn-chat/compaction":            {"user say hello", "end answered completed", "user /compact", "end answered"},
	"attn-chat/edit":                  {"user finish the notes", "end answered completed"},
	"attn-chat/failed-tool":           {"user list the missing folder", "end answered completed"},
	"attn-chat/interrupt-during-tool": {"user run the slow check", "notice interrupted", "end interrupted aborted_tools"},
	"attn-chat/lost-session":          {"user continue where we left off", "end failed unsent", "notice reset"},
	"attn-chat/rate-limit":            {"user answer despite the rate limit", "end answered completed"},
	"attn-chat/refusal-retry":         {"user write the risky summary", "end answered completed"},
	"attn-chat/resume":                {"user remember the word kestrel", "end answered completed", "user which word did I give you", "end answered completed"},
	"attn-chat/signed-out":            {"user answer while signed out", "end failed api_error signed_out"},
	"attn-chat/subagent":              {"user ask a subagent about the readme", "end answered completed"},
	"attn-chat/text":                  {"user say hello", "end answered completed"},
	"attn-chat/thinking":              {"user think, then greet", "end answered completed"},
	"attn-chat/tool-call":             {"user touch the marker file", "end answered completed"},
	"attn-chat/two-runs-one-batch":    {"user start the build in the background", "end answered completed"},
}

func (r *replay) runs() []string {
	var claudes []chatlog.Entry
	for _, e := range r.w.entries() {
		if n, ok := e.Data.(chatlog.Notice); ok && n.Event == chatlog.NoticeModel || strings.HasPrefix(e.ID, "other/") {
			continue
		}
		claudes = append(claudes, e)
	}
	return kinds(claudes)
}

// TestEveryAttnChatRecordingRunsThroughTheMapper is the chat replay: each attn-chat recording played by the stand-in
// claude under a real harness host, driven by attn's chat on a real chat log, writes the stdin the reference wrote,
// with the argv, env and lifecycle it had, and reads in the chat as the runs it held.
func TestEveryAttnChatRecordingRunsThroughTheMapper(t *testing.T) {
	for _, e := range attnChatRecordings(t) {
		t.Run(e.Name, func(t *testing.T) {
			r := newReplay(t, e, false)
			r.run()
			got := r.worldText(r.w.played(e.Recording.Meta))
			sdkparity.Compare(t, *e.Recording, got, sdkparity.ChatReplay)
			want, ok := runs[e.Name]
			if !ok {
				t.Fatalf("%s has no runs to read in the chat: add them to runs", e.Name)
			}
			if got := r.runs(); !slices.Equal(got, want) {
				t.Errorf("the chat reads\n%s\nwant\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
			}
			if forgot := r.w.head().AgentSession == ""; forgot != (e.Name == "attn-chat/lost-session") {
				t.Errorf("the chat's agent session is %q after the run", r.w.head().AgentSession)
			}
		})
	}
}

var (
	agentIDs = regexp.MustCompile(string(session) + `-[0-9a-f]{8}`)
	modelIDs = regexp.MustCompile(`model/[0-9a-f]{16}`)
	endLines = regexp.MustCompile(`(end/agent[0-9]+)/[0-9]+`)
	times    = regexp.MustCompile(`"at":[0-9]+`)
)

// timeline is the chat's entries as a reader sees them, without the times, agent ids and journal offsets that differ
// between two runs of the same scenario.
func timeline(t *testing.T, entries []chatlog.Entry) []string {
	t.Helper()
	agents := map[string]string{}
	var out []string
	for _, e := range entries {
		data, err := json.Marshal(e.Data)
		if err != nil {
			t.Fatal(err)
		}
		line := fmt.Sprintf("%s %T %s", e.ID, e.Data, data)
		line = agentIDs.ReplaceAllStringFunc(line, func(id string) string {
			if _, ok := agents[id]; !ok {
				agents[id] = fmt.Sprint("agent", len(agents))
			}
			return agents[id]
		})
		line = modelIDs.ReplaceAllString(line, "model/pick")
		line = endLines.ReplaceAllString(line, "$1/line")
		out = append(out, times.ReplaceAllString(line, `"at":0`))
	}
	return out
}

// TestEveryAttnChatRecordingCutAtEveryLineRunsAsUncut restarts attn's chat after each line the CLI writes, from what
// it committed, and holds the run to the uncut one: the same stdin to the CLI and the same timeline.
func TestEveryAttnChatRecordingCutAtEveryLineRunsAsUncut(t *testing.T) {
	for _, e := range attnChatRecordings(t) {
		t.Run(e.Name, func(t *testing.T) {
			whole := newReplay(t, e, false)
			whole.run()
			want := timeline(t, whole.w.entries())
			cut := newReplay(t, e, true)
			cut.run()
			sdkparity.Compare(t, *e.Recording, cut.worldText(cut.w.played(e.Recording.Meta)), sdkparity.ChatReplay)
			if got := timeline(t, cut.w.entries()); !slices.Equal(got, want) {
				t.Errorf("cut at every line, the timeline is\n%s\nuncut it is\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
			}
		})
	}
}
