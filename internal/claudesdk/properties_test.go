package claudesdk_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"
	"unicode/utf8"

	"pgregory.net/rapid"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
)

// effectLog writes each effect as one line, so two runs compare as strings.
type effectLog struct{ lines []string }

func (l *effectLog) add(format string, args ...any) {
	l.lines = append(l.lines, fmt.Sprintf(format, args...))
}

func (l *effectLog) count(effect string) int {
	n := 0
	for _, line := range l.lines {
		if strings.HasPrefix(line, effect) {
			n++
		}
	}
	return n
}

func (l *effectLog) Write(w claudesdk.Write)   { l.add("write %s", w.Line) }
func (l *effectLog) Yield(y claudesdk.Yield)   { l.add("yield %s", y.Message.Raw) }
func (l *effectLog) Ask(a claudesdk.Ask)       { l.add("ask %s %s", a.ID, a.Request.Subtype()) }
func (l *effectLog) Cancel(c claudesdk.Cancel) { l.add("cancel %s", c.ID) }
func (l *effectLog) Resolve(r claudesdk.Resolve) {
	l.add("resolve %s %s %v", r.Ref, r.Value, r.Err)
}
func (l *effectLog) RunOpened(r claudesdk.RunOpened) { l.add("run-opened %v", r.Self) }
func (l *effectLog) RunEnded(r claudesdk.RunEnded)   { l.add("run-ended %s", r.By) }
func (l *effectLog) CloseInput()                     { l.add("close-input") }
func (l *effectLog) Refused(r claudesdk.Refused)     { l.add("refused %v", r.Err) }
func (l *effectLog) Ended(e claudesdk.Ended)         { l.add("ended %v", e.Err) }

var frames = []string{
	`{"type":"system","subtype":"init","session_id":"s"}`,
	`{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}`,
	`{"type":"result","subtype":"success","is_error":false}`,
	`{"type":"result","subtype":"success","is_error":true}`,
	`{"type":"system","subtype":"session_state_changed","state":"running","sdk_host_only":true}`,
	`{"type":"system","subtype":"session_state_changed","state":"idle","sdk_host_only":true}`,
	`{"type":"keep_alive"}`,
	`{"type":"control_request","request_id":"cli-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}}`,
	`{"type":"control_request","request_id":"cli-2","request":{"subtype":"no_such_subtype"}}`,
	`{"type":"control_cancel_request","request_id":"cli-1"}`,
	`[1,2]`, `42`, `not json`, `{"no_type":true}`,
}

// script draws a sequence of events a CLI and a caller could produce, answering requests the core wrote.
func script(t *rapid.T, written func() []string) claudesdk.Event {
	switch rapid.IntRange(0, 10).Draw(t, "kind") {
	case 0, 1, 2:
		return claudesdk.Line{Text: []byte(rapid.SampledFrom(frames).Draw(t, "frame"))}
	case 3:
		ids := written()
		if len(ids) == 0 {
			return claudesdk.Line{Text: []byte(frames[0])}
		}
		id := rapid.SampledFrom(ids).Draw(t, "answered")
		return claudesdk.Line{Text: []byte(`{"type":"control_response","response":{"subtype":"success","request_id":"` + id + `","response":{}}}`)}
	case 4:
		return claudesdk.Send{Message: claudesdk.StringPrompt(rapid.StringN(0, 8, -1).Draw(t, "text"))}
	case 5:
		return claudesdk.Call{Ref: rapid.StringMatching("[a-z]{1,4}").Draw(t, "ref"), Request: claudesdk.InterruptRequest{}}
	case 6:
		return claudesdk.EndInput{}
	case 7:
		return rapid.SampledFrom([]claudesdk.Event{claudesdk.Close{}, claudesdk.Abort{}}).Draw(t, "end")
	case 8:
		return claudesdk.Exited{Code: claudesdk.Value(rapid.IntRange(0, 3).Draw(t, "code"))}
	case 9:
		return claudesdk.Tick{At: startupBudget}
	default:
		return claudesdk.Answer{ID: rapid.SampledFrom([]string{"cli-1", "cli-2"}).Draw(t, "ask")}
	}
}

const startupBudget = 1

func begun(t *rapid.T, log *effectLog) claudesdk.State {
	l, err := claudesdk.Prepare(claudesdk.Options{}, nil)
	if err != nil {
		t.Fatal(err)
	}
	return claudesdk.Begin(l, claudesdk.Beginning{
		Seed:              rapid.Uint64().Draw(t, "seed"),
		StringPrompt:      rapid.Bool().Draw(t, "string prompt"),
		Startup:           rapid.Bool().Draw(t, "startup"),
		InitializeTimeout: claudesdk.Value(int64(startupBudget)),
	}, log)
}

func requestIDs(lines []string) []string {
	var ids []string
	for _, l := range lines {
		text, ok := strings.CutPrefix(l, "write ")
		if !ok {
			continue
		}
		var frame struct {
			Type      string `json:"type"`
			RequestID string `json:"request_id"`
		}
		if json.Unmarshal([]byte(text), &frame) == nil && frame.Type == "control_request" {
			ids = append(ids, frame.RequestID)
		}
	}
	return ids
}

// TestTheZeroStateRefusesEveryEvent: only Begin makes a usable State, so nothing reaches a CLI before initialize.
func TestTheZeroStateRefusesEveryEvent(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		log := &effectLog{}
		ev := script(t, func() []string { return []string{"x"} })
		claudesdk.Step(claudesdk.State{}, ev, log)
		if len(log.lines) != 1 || !strings.HasPrefix(log.lines[0], "refused ") {
			t.Fatalf("the zero state answered %T with %q", ev, log.lines)
		}
	})
}

// TestTheCoreKeepsItsInvariants: over any sequence of events, initialize is the first line written, request ids
// never repeat, runs open and end in turn, each call resolves once by the end and at once past a close, nothing follows
// the end, and a state decoded from its encoding steps as the state itself.
func TestTheCoreKeepsItsInvariants(t *testing.T) {
	rapid.Check(t, func(t *rapid.T) {
		log := &effectLog{}
		s := begun(t, log)
		events := rapid.SliceOfN(rapid.Custom(func(t *rapid.T) claudesdk.Event {
			return script(t, func() []string { return requestIDs(log.lines) })
		}), 0, 40).Draw(t, "events")
		cut := rapid.IntRange(0, len(events)).Draw(t, "cut")
		var decodedLog *effectLog
		var decoded claudesdk.State
		calls, closed, ended := 1, false, false
		for i, ev := range events {
			if _, ok := ev.(claudesdk.Call); ok && !ended {
				calls++
			}
			if i == cut {
				var err error
				if decoded, err = claudesdk.DecodeState(s.Encode()); err != nil {
					t.Fatal(err)
				}
				decodedLog = &effectLog{}
			}
			s = claudesdk.Step(s, ev, log)
			ended = slices.ContainsFunc(log.lines, func(l string) bool { return strings.HasPrefix(l, "ended") })
			if _, ok := ev.(claudesdk.Close); ok {
				closed = true
			}
			if resolved := log.count("resolve"); closed && resolved != calls {
				t.Fatalf("after event %d, past a close, %d of %d calls are resolved", i, resolved, calls)
			}
			if decodedLog != nil {
				decoded = claudesdk.Step(decoded, ev, decodedLog)
				if got, want := decodedLog.lines, log.lines[len(log.lines)-len(decodedLog.lines):]; !slices.Equal(got, want) {
					t.Fatalf("after event %d the decoded state did %q, the state did %q", i, got, want)
				}
			}
		}
		if !strings.Contains(log.lines[0], `"subtype":"initialize"`) {
			t.Fatalf("the first effect is %q", log.lines[0])
		}
		ids := requestIDs(log.lines)
		slices.Sort(ids)
		if len(slices.Compact(slices.Clone(ids))) != len(ids) {
			t.Fatalf("request ids repeat: %q", ids)
		}
		open, resolved := false, 0
		for i, l := range log.lines {
			switch {
			case strings.HasPrefix(l, "resolve"):
				resolved++
			case strings.HasPrefix(l, "run-opened"):
				if open {
					t.Fatalf("effect %d opens a run inside an open run", i)
				}
				open = true
			case strings.HasPrefix(l, "run-ended"):
				if !open {
					t.Fatalf("effect %d ends a run that is not open", i)
				}
				open = false
			case strings.HasPrefix(l, "ended"):
				if rest := log.lines[i+1:]; len(rest) > 0 {
					t.Fatalf("the core went on after it ended: %q", rest)
				}
			}
		}
		if resolved > calls || ended && resolved != calls {
			t.Fatalf("%d calls resolved %d times, ended %v", calls, resolved, ended)
		}
	})
}

// TestADecodedStateStepsAsTheStateOverEveryRecording: cut any recording's events anywhere, and the state decoded from
// the cut steps through the rest exactly as the state itself.
func TestADecodedStateStepsAsTheStateOverEveryRecording(t *testing.T) {
	var recordings [][]claudesdk.Event
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		events := []claudesdk.Event{claudesdk.Send{Message: claudesdk.StringPrompt("x")}, claudesdk.EndInput{}}
		for _, ev := range e.Recording.Wire {
			switch {
			case ev.Proc != 0:
			case ev.Dir == sdkparity.DirOut && ev.Line != nil && !ev.Unterminated:
				events = append(events, claudesdk.Line{Text: ev.Line})
			case ev.Dir == sdkparity.DirExit && ev.Code != nil:
				events = append(events, claudesdk.Exited{Code: claudesdk.Value(*ev.Code)})
			}
		}
		recordings = append(recordings, events)
	}
	rapid.Check(t, func(t *rapid.T) {
		events := rapid.SampledFrom(recordings).Draw(t, "recording")
		cut := rapid.IntRange(0, len(events)).Draw(t, "cut")
		log := &effectLog{}
		s := begun(t, log)
		for _, ev := range events[:cut] {
			s = claudesdk.Step(s, ev, log)
		}
		decoded, err := claudesdk.DecodeState(s.Encode())
		if err != nil {
			t.Fatal(err)
		}
		want, got := &effectLog{}, &effectLog{}
		for _, ev := range events[cut:] {
			s = claudesdk.Step(s, ev, want)
			decoded = claudesdk.Step(decoded, ev, got)
		}
		if !slices.Equal(got.lines, want.lines) {
			t.Fatalf("the decoded state did %q, the state did %q", got.lines, want.lines)
		}
	})
}

// TestEveryRecordedLineRoundTrips: a frame in valid UTF-8 reaches the caller as the CLI's bytes, unchanged, whatever
// its kind. Invalid UTF-8 is decoded as the SDK decodes it, which lifecycle/invalid-utf8 replays.
func TestEveryRecordedLineRoundTrips(t *testing.T) {
	lines := 0
	for _, e := range corpus.Load(t) {
		if e.Recording == nil {
			continue
		}
		for _, ev := range e.Recording.Wire {
			if ev.Dir != sdkparity.DirOut || ev.Line == nil || ev.Unterminated || !utf8.Valid(ev.Line) {
				continue
			}
			l, err := claudesdk.Prepare(claudesdk.Options{}, nil)
			if err != nil {
				t.Fatal(err)
			}
			log := &effectLog{}
			s := claudesdk.Begin(l, claudesdk.Beginning{}, log)
			log.lines = nil
			claudesdk.Step(s, claudesdk.Line{Text: ev.Line}, log)
			yielded := 0
			for _, got := range log.lines {
				if raw, ok := strings.CutPrefix(got, "yield "); ok {
					yielded++
					if raw != string(ev.Line) {
						t.Errorf("%s seq %d: yielded %s, the CLI wrote %s", e.Name, ev.Seq, raw, ev.Line)
					}
				}
			}
			if yielded > 1 {
				t.Errorf("%s seq %d: yielded %d times", e.Name, ev.Seq, yielded)
			}
			lines++
		}
	}
	if lines == 0 {
		t.Fatal("the corpus holds no stdout line")
	}
}
