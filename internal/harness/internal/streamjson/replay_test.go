package streamjson_test

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"math"
	"path/filepath"
	"reflect"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/protocol"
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
	PermissionMode string `json:"permissionMode"`
	Resume         string `json:"resume"`
	Model          string `json:"model"`
	Effort         string `json:"effort"`
	SystemPrompt   struct {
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
	return stand{scenario: filepath.Join(dir, "scenarios", e.Name+".json"), recording: filepath.Join(dir, "recordings", e.Name), files: e.Scenario.Files}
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

func newReplay(t *testing.T, e corpus.Entry, s stand) *replay {
	t.Helper()
	first := optionsOf(t, e.Scenario.Queries[0])
	r := &replay{w: newWorld(t, s, first.SystemPrompt.Append), e: e, catchUps: map[string]string{}, cut: s.gated}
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
	head := r.w.head()
	desired := head.Desired
	desired.PermissionMode = protocol.ChatPermissionModeAcceptEdits
	if first.PermissionMode == "auto" {
		desired.PermissionMode = protocol.ChatPermissionModeAuto
	}
	if _, err := r.w.chat().Commit(ctx, chatlog.Batch{Desired: &desired, DesiredExpectedGen: &head.DesiredGen}); err != nil {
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
				if err := w.h.Interrupt(ctx, session, fmt.Sprint("stop/", proc), nil); err != nil {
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
	"attn-chat/background-command":    {"user start the build in the background", "end answered completed", "notice background", "end answered completed"},
	"attn-chat/catch-up":              {"attn Continue.", "end answered completed"},
	"attn-chat/compaction":            {"user say hello", "end answered completed", "user /compact", "notice compacted", "end answered"},
	"attn-chat/edit":                  {"user finish the notes", "end answered completed"},
	"attn-chat/failed-tool":           {"user list the missing folder", "end answered completed"},
	"attn-chat/interrupt-during-tool": {"user run the slow check", "notice interrupted", "end interrupted aborted_tools"},
	"attn-chat/lost-session":          {"user continue where we left off", "end failed unsent not started", "notice reset"},
	"attn-chat/rate-limit":            {"user answer despite the rate limit", "end answered completed"},
	"attn-chat/refusal-retry":         {"user write the risky summary", "notice info", "end answered completed"},
	"attn-chat/resume":                {"user remember the word kestrel", "end answered completed", "user which word did I give you", "end answered completed"},
	"attn-chat/signed-out":            {"user answer while signed out", "end failed api_error signed_out"},
	"attn-chat/steer":                 {"user run the build", "user and say the second line", "end answered completed"},
	"attn-chat/subagent":              {"user ask a subagent about the readme", "end answered completed"},
	"attn-chat/text":                  {"user say hello", "end answered completed"},
	"attn-chat/thinking":              {"user think, then greet", "end answered completed"},
	"attn-chat/tool-call":             {"user touch the marker file", "end answered completed"},
	"attn-chat/two-runs-one-batch":    {"user start the build in the background", "end answered completed"},
}

func (r *replay) runs() []string {
	var claudes []chatlog.Entry
	for _, e := range r.w.entries() {
		switch d := e.Data.(type) {
		case chatlog.Assistant, chatlog.Reasoning, chatlog.Call:
			continue
		case chatlog.Notice:
			if d.Event == chatlog.NoticeModel || d.Event == chatlog.NoticeCommands {
				continue
			}
		}
		if strings.HasPrefix(e.ID, "other/") {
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
			r := newReplay(t, e, standFor(t, e))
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
	modelIDs = regexp.MustCompile(`^model/[0-9a-f]{16}$`)
	times    = regexp.MustCompile(`"(at|started|ended)":[0-9]+`)
)

// timeline is the chat's entries as a reader sees them, without the times, agent ids and journal offsets that differ
// between two runs of the same scenario.
func timeline(t *testing.T, entries []chatlog.Entry) []string {
	t.Helper()
	agents := map[string]string{}
	maskAgent := func(s string) string {
		return agentIDs.ReplaceAllStringFunc(s, func(id string) string {
			if _, ok := agents[id]; !ok {
				agents[id] = fmt.Sprint("agent", len(agents))
			}
			return agents[id]
		})
	}
	var out []string
	for _, e := range entries {
		data, err := json.Marshal(e.Data)
		if err != nil {
			t.Fatal(err)
		}
		id := maskEntryID(maskAgent(e.ID))
		body := times.ReplaceAllString(maskAgent(string(data)), `"$1":0`)
		out = append(out, fmt.Sprintf("%s %T %s", id, e.Data, body))
	}
	return out
}

func maskEntryID(id string) string {
	if modelIDs.MatchString(id) {
		return "model/pick"
	}
	parts := strings.Split(id, "/")
	if len(parts) < 3 || parts[0] == "c" {
		return id
	}
	agentAt := slices.IndexFunc(parts[1:], isAgentPart)
	if agentAt < 0 {
		return id
	}
	for i := agentAt + 2; i < len(parts); i++ {
		if allDigits(parts[i]) {
			parts[i] = "line"
			return strings.Join(parts, "/")
		}
	}
	return id
}

func isAgentPart(part string) bool {
	rest, ok := strings.CutPrefix(part, "agent")
	return ok && allDigits(rest)
}

func allDigits(s string) bool {
	if s == "" {
		return false
	}
	for i := range len(s) {
		if s[i] < '0' || s[i] > '9' {
			return false
		}
	}
	return true
}

// TestEveryAttnChatRecordingCutAtEveryLineRunsAsUncut restarts attn's chat after each line the CLI writes, from what
// it committed, and holds the run to the uncut one: the same stdin to the CLI and the same timeline. The CLI writes the
// idle frame after a result without reading stdin, so the tap catches the SDK's next line on either side of it: in 37
// of 80 reference runs of attn-chat/compaction on SDK 0.3.353 (2026-12-20) the /compact prompt came before the idle.
// attn's chat sends only once the CLI is idle, and a recording with such a line runs again with it on the other side.
func TestEveryAttnChatRecordingCutAtEveryLineRunsAsUncut(t *testing.T) {
	flipped := 0
	for _, e := range attnChatRecordings(t) {
		other, moved := otherSideOfEachIdle(*e.Recording)
		if moved > 0 {
			flipped++
		}
		t.Run(e.Name, func(t *testing.T) {
			requireCutRunsAsUncut(t, e, standFor(t, e))
			if moved == 0 {
				return
			}
			t.Run("stdin on the other side of the idle", func(t *testing.T) {
				s := standFor(t, e)
				s.recording = t.TempDir()
				if err := other.Write(s.recording); err != nil {
					t.Fatal(err)
				}
				e.Recording = &other
				requireCutRunsAsUncut(t, e, s)
			})
		})
	}
	if flipped == 0 {
		t.Error("no attn-chat recording has a stdin line beside the idle after a result")
	}
}

func requireCutRunsAsUncut(t *testing.T, e corpus.Entry, s stand) {
	t.Helper()
	whole := newReplay(t, e, s)
	whole.run()
	wholeEntries := whole.w.entries()
	want := timeline(t, wholeEntries)
	requireNoUnmaskedJournalOffsets(t, wholeEntries, want, whole.w.offsets)
	s.gated = true
	cut := newReplay(t, e, s)
	cut.run()
	sdkparity.Compare(t, *e.Recording, cut.worldText(cut.w.played(e.Recording.Meta)), sdkparity.ChatReplay)
	cutEntries := cut.w.entries()
	got := timeline(t, cutEntries)
	requireNoUnmaskedJournalOffsets(t, cutEntries, got, cut.w.offsets)
	if !slices.Equal(got, want) {
		t.Errorf("cut at every line, the timeline is\n%s\nuncut it is\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
	}
}

func requireNoUnmaskedJournalOffsets(t *testing.T, entries []chatlog.Entry, lines []string, offsets map[int64]bool) {
	t.Helper()
	for i, e := range entries {
		id, _, _ := strings.Cut(lines[i], " ")
		for part := range strings.SplitSeq(id, "/") {
			if n, err := strconv.ParseInt(part, 10, 64); err == nil && offsets[n] {
				t.Errorf("timeline left journal offset %d unmasked in %q (raw id %q)", n, id, e.ID)
			}
		}
	}
}

// otherSideOfEachIdle is rec as the tap would have caught it had each run of stdin lines next to the idle frame after a
// result come on that idle's other side, and how many runs it moved.
func otherSideOfEachIdle(rec sdkparity.Recording) (sdkparity.Recording, int) {
	wire := slices.Clone(rec.Wire)
	moved := 0
	for i := range wire {
		if !isResultLine(wire[i]) {
			continue
		}
		end := i + 1
		for end < len(wire) && wire[end].Proc == wire[i].Proc && (wire[end].Dir == sdkparity.DirIn || isIdleLine(wire[end])) {
			end++
		}
		block := wire[i+1 : end]
		switch {
		case len(block) < 2:
		case isIdleLine(block[0]) && !slices.ContainsFunc(block[1:], isIdleLine):
			idle := block[0]
			copy(block, block[1:])
			block[len(block)-1] = idle
			moved++
		case isIdleLine(block[len(block)-1]) && !slices.ContainsFunc(block[:len(block)-1], isIdleLine):
			idle := block[len(block)-1]
			copy(block[1:], block[:len(block)-1])
			block[0] = idle
			moved++
		}
	}
	rec.Wire = wire
	return rec, moved
}

func isResultLine(e sdkparity.WireEvent) bool {
	return e.Dir == sdkparity.DirOut && kindMatches("result", sdkparity.FrameKind(e.Line))
}

func isIdleLine(e sdkparity.WireEvent) bool {
	var frame struct {
		Subtype string `json:"subtype"`
		State   string `json:"state"`
	}
	return e.Dir == sdkparity.DirOut && json.Unmarshal(e.Line, &frame) == nil && frame.Subtype == "session_state_changed" && frame.State == "idle"
}

func dataOf[T chatlog.Data](entries []chatlog.Entry) []T {
	var out []T
	for _, e := range entries {
		if d, ok := e.Data.(T); ok {
			out = append(out, d)
		}
	}
	return out
}

// toolResultOf is the text the recording's CLI gave the model as a call's result, whatever words the recording holds.
func toolResultOf(t *testing.T, rec sdkparity.Recording, toolUse string) string {
	t.Helper()
	for _, e := range rec.Wire {
		if e.Dir != sdkparity.DirOut || sdkparity.FrameKind(e.Line) != "user" {
			continue
		}
		var frame struct {
			Message struct {
				Content []struct {
					ToolUseID string `json:"tool_use_id"`
					Content   string `json:"content"`
				} `json:"content"`
			} `json:"message"`
		}
		if json.Unmarshal(e.Line, &frame) != nil {
			continue
		}
		for _, c := range frame.Message.Content {
			if c.ToolUseID == toolUse {
				return c.Content
			}
		}
	}
	t.Fatalf("the recording gives call %s no result", toolUse)
	return ""
}

// shown is a call as its row shows it: the times it ran and the input it was given left out.
func shown(c chatlog.Call) chatlog.Call {
	c.Input, c.Started, c.Ended = nil, 0, 0
	return c
}

func requireCalls(t *testing.T, r *replay, want ...chatlog.Call) {
	t.Helper()
	got := dataOf[chatlog.Call](r.w.entries())
	if len(got) != len(want) {
		t.Fatalf("the chat holds %d calls %+v, want %d", len(got), got, len(want))
	}
	for i := range got {
		if g := shown(got[i]); !reflect.DeepEqual(g, want[i]) {
			t.Errorf("call %d shows %s, want %s", i, jsonOf(t, g), jsonOf(t, want[i]))
		}
		if got[i].Started == 0 || got[i].Ended < got[i].Started {
			t.Errorf("call %d ran from %d to %d, want both times", i, got[i].Started, got[i].Ended)
		}
	}
}

func requireSaid(t *testing.T, r *replay, want ...string) {
	t.Helper()
	var got []string
	for _, e := range r.w.entries() {
		switch d := e.Data.(type) {
		case chatlog.Assistant:
			got = append(got, "assistant "+d.Text)
		case chatlog.Reasoning:
			got = append(got, "reasoning "+d.Text)
		}
	}
	if !slices.Equal(got, want) {
		t.Fatalf("Claude says\n%s\nwant\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
	}
}

func callOf(t *testing.T, r *replay, name string) string {
	t.Helper()
	for _, e := range r.w.entries() {
		if c, ok := e.Data.(chatlog.Call); ok && c.Name == name {
			return e.ID[strings.LastIndex(e.ID, "/")+1:]
		}
	}
	t.Fatalf("the chat holds no %s call", name)
	return ""
}

// endsShown is how each run's end reads in the chat: its tokens, what the conversation has cost so far, how full the
// context is and the model.
func endsShown(r *replay) []chatlog.End {
	var out []chatlog.End
	for _, end := range dataOf[chatlog.End](r.w.entries()) {
		out = append(out, chatlog.End{Usage: end.Usage, Cost: end.Cost, Context: end.Context, Model: end.Model})
	}
	return out
}

// TestTheAttnChatRecordingsShowTheirWorkAsTheACPChatShowedIt holds what Claude did in each recording to the rows the
// chat showed for the same work over ACP: text and reasoning as one row per block, a call by its tool's kind with its
// subject, an edit with its diff, a failed call, and each run's end with its tokens, the conversation's cost, how full
// the context is and the model. The context is the last model call's input, cached and output tokens out of the model's
// window, as ACP's usage_update counted it (spike journal claude-a: 2 + 4 + 19,234 + 75 = 19,315 of 1,000,000).
func TestTheAttnChatRecordingsShowTheirWorkAsTheACPChatShowedIt(t *testing.T) {
	usd := func(amount float64) *chatlog.Cost { return &chatlog.Cost{Amount: amount, Currency: "USD"} }
	opus := func(input, output int64, cost float64) chatlog.End {
		return chatlog.End{Usage: &chatlog.Usage{Input: input, Output: output}, Cost: usd(cost), Context: &chatlog.Context{Used: 1202, Size: 1_000_000}, Model: "claude-opus-5-6"}
	}
	checks := map[string]func(t *testing.T, r *replay){
		"attn-chat/text": func(t *testing.T, r *replay) {
			requireSaid(t, r, "assistant Hello from the scripted model.")
			if got, want := endsShown(r), []chatlog.End{opus(1200, 2, 0.00484)}; !reflect.DeepEqual(got, want) {
				t.Errorf("the run ends %s, want %s", jsonOf(t, got), jsonOf(t, want))
			}
		},
		"attn-chat/thinking": func(t *testing.T, r *replay) {
			requireSaid(t, r, "reasoning A greeting needs no tools.", "assistant Hello after thinking.")
		},
		"attn-chat/tool-call": func(t *testing.T, r *replay) {
			bash := callOf(t, r, "Bash")
			requireCalls(t, r, chatlog.Call{Tool: chatlog.ToolExecute, Name: "Bash", Title: "Touch the marker file", Subject: "touch marker", Status: chatlog.CallDone, Approval: &chatlog.Approval{State: chatlog.ApprovalAllowed, Choice: chatlog.ChoiceNow}, Output: chatlog.Output{Text: toolResultOf(t, *r.e.Recording, bash)}})
			requireSaid(t, r, "assistant Noted.")
			if got, want := endsShown(r), []chatlog.End{opus(2400, 4, 0.00968)}; !reflect.DeepEqual(got, want) {
				t.Errorf("the run ends %s, want %s", jsonOf(t, got), jsonOf(t, want))
			}
		},
		"attn-chat/edit": func(t *testing.T, r *replay) {
			rec := *r.e.Recording
			requireCalls(t, r,
				chatlog.Call{Tool: chatlog.ToolRead, Name: "Read", Subject: "notes.txt", Status: chatlog.CallDone, Output: chatlog.Output{Text: "draft notes\n", FirstLine: 1}},
				chatlog.Call{Tool: chatlog.ToolEdit, Name: "Edit", Subject: "notes.txt", Status: chatlog.CallDone, Diff: &chatlog.Diff{Added: 1, Removed: 1, Patch: "-draft\n+final"}, Approval: &chatlog.Approval{State: chatlog.ApprovalAllowed, Choice: chatlog.ChoiceNow}, Output: chatlog.Output{Text: toolResultOf(t, rec, callOf(t, r, "Edit"))}},
			)
		},
		"attn-chat/failed-tool": func(t *testing.T, r *replay) {
			requireCalls(t, r, chatlog.Call{Tool: chatlog.ToolExecute, Name: "Bash", Title: "List the missing folder", Subject: "ls does-not-exist", Status: chatlog.CallFailed, Output: chatlog.Output{Text: toolResultOf(t, *r.e.Recording, callOf(t, r, "Bash"))}})
			if got := dataOf[chatlog.End](r.w.entries()); len(got) != 1 || got[0].Outcome != chatlog.Answered {
				t.Errorf("the run ends %+v, want it answered: a failed call does not fail the run", got)
			}
		},
		"attn-chat/compaction": func(t *testing.T, r *replay) {
			compacted := chatlog.End{Usage: &chatlog.Usage{}, Cost: usd(0.00968), Model: "claude-opus-5-6"}
			if got, want := endsShown(r), []chatlog.End{opus(1200, 2, 0.00484), compacted}; !reflect.DeepEqual(got, want) {
				t.Errorf("the runs end %s, want %s: /compact calls no model, so its end shows no context", jsonOf(t, got), jsonOf(t, want))
			}
		},
		"attn-chat/resume": func(t *testing.T, r *replay) {
			if got, want := endsShown(r), []chatlog.End{opus(1200, 2, 0.00484), opus(1200, 2, 0.00968)}; !reflect.DeepEqual(got, want) {
				t.Errorf("the runs end %s, want %s", jsonOf(t, got), jsonOf(t, want))
			}
			var spent []float64
			for _, o := range r.w.reports.spentNow() {
				spent = append(spent, math.Round(o.Usage.ReportedCostUSD*1e9)/1e9)
			}
			if want := []float64{0.00484, 0.00484}; !slices.Equal(spent, want) {
				t.Errorf("attn was told the runs spent %v USD, want each run's own %v", spent, want)
			}
		},
	}
	for _, e := range attnChatRecordings(t) {
		check, ok := checks[e.Name]
		if !ok {
			continue
		}
		t.Run(e.Name, func(t *testing.T) {
			r := newReplay(t, e, standFor(t, e))
			r.run()
			check(t, r)
		})
	}
}

func noticesOf(r *replay, event chatlog.NoticeEvent) []string {
	var out []string
	for _, n := range dataOf[chatlog.Notice](r.w.entries()) {
		if n.Event == event {
			out = append(out, n.Text)
		}
	}
	return out
}

// TestTheAttnChatRecordingsShowWhatTheSDKAddsToAChat holds the rows the SDK's frames add to a chat (D11): a subagent as
// the one Agent call that started it, its status, report and duration from the task frames; a notice before a turn
// Claude starts after its background work ends; a compaction notice in place of /compact's replayed output; and the
// lines Claude Code shows of itself, such as why it retried a refused response.
func TestTheAttnChatRecordingsShowWhatTheSDKAddsToAChat(t *testing.T) {
	checks := map[string]func(t *testing.T, r *replay){
		"attn-chat/subagent": func(t *testing.T, r *replay) {
			calls := dataOf[chatlog.Call](r.w.entries())
			if len(calls) != 1 {
				t.Fatalf("the chat holds calls %s, want the one Agent call", jsonOf(t, calls))
			}
			agent := calls[0]
			taskID, duration := recordedTaskNotification(t, *r.e.Recording)
			want := chatlog.Call{Tool: chatlog.ToolAgent, Name: "Agent", Subject: "Inspect the readme", Status: chatlog.CallDone, Output: chatlog.Output{Text: "The readme is one line long."}, Task: taskID}
			if got := shown(agent); !reflect.DeepEqual(got, want) {
				t.Errorf("the subagent shows %s, want %s", jsonOf(t, got), jsonOf(t, want))
			}
			if took := agent.Ended - agent.Started; took != duration {
				t.Errorf("the subagent ran %d ms, want the %d ms its task_notification counts", took, duration)
			}
		},
		"attn-chat/background-command": func(t *testing.T, r *replay) {
			if got, want := noticesOf(r, chatlog.NoticeBackground), []string{"Build in the background finished"}; !slices.Equal(got, want) {
				t.Errorf("the chat notes %q, want %q before Claude's own turn", got, want)
			}
			if calls := dataOf[chatlog.Call](r.w.entries()); len(calls) != 1 || calls[0].Status != chatlog.CallDone || calls[0].Task != "" {
				t.Errorf("the chat holds calls %s, want the one command, done once it went to the background", jsonOf(t, calls))
			}
		},
		"attn-chat/compaction": func(t *testing.T, r *replay) {
			before, after := recordedCompactBoundary(t, *r.e.Recording)
			want := []chatlog.Compaction{{Trigger: chatlog.CompactRequest, Before: before, After: after}}
			if got := compactionsOf(r, chatlog.NoticeCompacted); !slices.Equal(got, want) {
				t.Errorf("the chat notes the compactions %+v, want %+v from compact_boundary", got, want)
			}
			requireSaid(t, r, "assistant Hello from the scripted model.")
		},
		"attn-chat/refusal-retry": func(t *testing.T, r *replay) {
			want := []string{"Opus 5.6's safeguards stopped the response above · continuing once with that noted"}
			if got := noticesOf(r, chatlog.NoticeInfo); !slices.Equal(got, want) {
				t.Errorf("the chat notes %q, want %q", got, want)
			}
			requireSaid(t, r, "assistant I can't help with that.", "assistant Noted.")
		},
	}
	for _, e := range attnChatRecordings(t) {
		check, ok := checks[e.Name]
		if !ok {
			continue
		}
		t.Run(e.Name, func(t *testing.T) {
			r := newReplay(t, e, standFor(t, e))
			r.run()
			check(t, r)
		})
	}
}

func recordedTaskNotification(t *testing.T, rec sdkparity.Recording) (taskID string, durationMS int64) {
	t.Helper()
	for _, e := range rec.Wire {
		if e.Dir != sdkparity.DirOut || sdkparity.FrameKind(e.Line) != "system/task_notification" {
			continue
		}
		var frame struct {
			TaskID string `json:"task_id"`
			Usage  struct {
				DurationMS int64 `json:"duration_ms"`
			} `json:"usage"`
		}
		if err := json.Unmarshal(e.Line, &frame); err != nil {
			t.Fatalf("decode task_notification: %v", err)
		}
		if frame.TaskID == "" || frame.Usage.DurationMS <= 0 {
			t.Fatalf("task_notification %s lacks task_id or positive duration_ms", e.Line)
		}
		return frame.TaskID, frame.Usage.DurationMS
	}
	t.Fatal("the recording has no system/task_notification")
	return "", 0
}

func recordedCompactBoundary(t *testing.T, rec sdkparity.Recording) (before, after int64) {
	t.Helper()
	for _, e := range rec.Wire {
		if e.Dir != sdkparity.DirOut || sdkparity.FrameKind(e.Line) != "system/compact_boundary" {
			continue
		}
		var frame struct {
			Metadata struct {
				PreTokens  int64 `json:"pre_tokens"`
				PostTokens int64 `json:"post_tokens"`
			} `json:"compact_metadata"`
		}
		if err := json.Unmarshal(e.Line, &frame); err != nil {
			t.Fatalf("decode compact_boundary: %v", err)
		}
		if frame.Metadata.PreTokens <= 0 || frame.Metadata.PostTokens <= 0 {
			t.Fatalf("compact_boundary %s lacks positive token counts", e.Line)
		}
		return frame.Metadata.PreTokens, frame.Metadata.PostTokens
	}
	t.Fatal("the recording has no system/compact_boundary")
	return 0, 0
}

func compactionsOf(r *replay, event chatlog.NoticeEvent) []chatlog.Compaction {
	var out []chatlog.Compaction
	for _, n := range dataOf[chatlog.Notice](r.w.entries()) {
		if n.Compaction != nil && n.Event == event {
			out = append(out, *n.Compaction)
		}
	}
	return out
}

func jsonOf(t *testing.T, v any) string {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}
