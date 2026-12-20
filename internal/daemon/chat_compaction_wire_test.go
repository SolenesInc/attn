package daemon_test

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (s *chatScreen) state() protocol.ChatState {
	s.t.Helper()
	raw, err := json.Marshal(s.held["state"])
	if err != nil {
		s.t.Fatal(err)
	}
	var state protocol.ChatState
	if err := json.Unmarshal(raw, &state); err != nil {
		s.t.Fatalf("the chat's state %s: %v", raw, err)
	}
	return state
}

// awaitState acknowledges what the screen applied until the chat's state is one match accepts.
func (s *chatScreen) awaitState(match func(protocol.ChatState) bool) protocol.ChatState {
	s.t.Helper()
	for {
		if state := s.state(); match(state) {
			return state
		}
		s.ack(s.n)
		s.next()
	}
}

func (s *chatScreen) compactionLines() []string {
	var lines []string
	for _, r := range s.rows {
		if r.Tag == "notice" && strings.HasPrefix(r.Event, "compact") {
			lines = append(lines, r.Text)
		}
	}
	return lines
}

func compactionLines(rows []chatRow) []string {
	var lines []string
	for _, r := range rows {
		if r.Tag == "notice" && strings.HasPrefix(r.Event, "compact") {
			lines = append(lines, r.Text)
		}
	}
	return lines
}

func statusIs(status protocol.ChatStatus) func(protocol.ChatState) bool {
	return func(s protocol.ChatState) bool { return s.Status == status }
}

// gate is a fifo the scripted ACP agent waits on, and the opening that lets it go on.
func gate(t *testing.T, name string) (string, func()) {
	t.Helper()
	path := filepath.Join(t.TempDir(), name)
	if err := syscall.Mkfifo(path, 0o600); err != nil {
		t.Fatal(err)
	}
	return path, func() {
		f, err := os.OpenFile(path, os.O_WRONLY, 0)
		if err != nil {
			t.Fatal(err)
		}
		f.Close()
	}
}

func compactingSession(s protocol.Session) bool {
	return s.State == protocol.SessionStateWorking && protocol.Deref(s.StateReason) == "compacting"
}

// sinceStaysAtTheStart checks the chat shows it compacting since the compaction's line was written, also once the
// clock has moved on.
func sinceStaysAtTheStart(t *testing.T, w *world, screen *chatScreen, running string) {
	t.Helper()
	compacting := screen.awaitState(statusIs(protocol.ChatStatusCompacting))
	line := screen.awaitRow(func(r chatRow) bool { return r.Tag == "notice" && r.Event == "compacting" })
	if line.Text != running || line.At == 0 || compacting.Since == nil || int64(*compacting.Since) != line.At {
		t.Fatalf("while compacting the chat shows %q at %d, since %v, want %q since its line", line.Text, line.At, compacting.Since, running)
	}
	w.advance(10 * time.Minute)
	if again := screen.state(); again.Status != protocol.ChatStatusCompacting || int64(*again.Since) != line.At {
		t.Fatalf("ten minutes into the compaction the chat is %s since %v, want compacting since %d", again.Status, again.Since, line.At)
	}
}

func TestAClaudeChatThatCompactsWhenFullShowsItCompactingThenOneLineWithItsSizes(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session := claudeChatFake().idle(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	mark := sendToChat(t, app, session, "words-1", "fill the context")
	w.HeadlessTask().AnswerWithContext("filled", 980_009)
	turnEnded(app, session, mark)
	sized := screen.awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
	if *sized.ContextWindow != 1_000_000 || protocol.Deref(sized.CompactThreshold) != 967_000 || protocol.Deref(sized.Context) != 980_009 {
		t.Fatalf("the chat's state is %+v, want a 1,000,000-token window compacting at 967,000 with 980,009 used", sized)
	}

	mark = sendToChat(t, app, session, "words-2", "one more")
	w.HeadlessTask().StartCompacting()
	testworld.AwaitSessionSince(app, mark, session, compactingSession)
	sinceStaysAtTheStart(t, w, screen, "Compacting when full…")
	w.HeadlessTask().Compacted(980_009, 2_900)
	w.HeadlessTask().Answer("after the compaction")
	turnEnded(app, session, mark)

	if got, want := compactionLines(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows), []string{"Compacted when full · 980k → 2.9k tokens"}; strings.Join(got, "|") != strings.Join(want, "|") {
		t.Fatalf("the chat's compaction lines are %q, want %q", got, want)
	}
	if state := screen.awaitState(statusIs(protocol.ChatStatusIdle)); protocol.Deref(state.Context) != 2_900 {
		t.Fatalf("after the compaction the chat shows %v used, want the 2,900 the compaction left", state.Context)
	}
}

func TestAClaudeChatThatCompactsWhileIdleShowsItWorkingToThePhoneAndOpensNoTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "phone_access_enabled", "true")
	session := claudeChatFake().idle(t, w, app)
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.hello(homegateway.APIVersion)
	var welcome homegateway.HomeGatewayWelcome
	phone.next("welcome", &welcome)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	mark := sendToChat(t, app, session, "words-1", "hello")
	w.HeadlessTask().AnswerThenIdle("hi")
	turnEnded(app, session, mark)
	settleAgentTurn(t, w, app, session)
	settled := queriedSession(t, w.Client(), session)

	compacting := len(app.Log())
	w.HeadlessTask().StartCompacting()
	testworld.AwaitSessionSince(app, compacting, session, compactingSession)
	phoneSees(t, phone, session, homegateway.HomeGatewaySessionStateWorking)
	sinceStaysAtTheStart(t, w, screen, "Compacting while idle…")
	w.HeadlessTask().Compacted(400_000, 30_000)
	w.HeadlessTask().Answer("")
	ended := testworld.AwaitSessionSince(app, compacting, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	phoneSees(t, phone, session, homegateway.HomeGatewaySessionStateIdle)

	if protocol.Deref(ended.TurnOwed) || protocol.Deref(ended.TurnOpenedAt) != protocol.Deref(settled.TurnOpenedAt) {
		t.Fatalf("after the idle compaction the chat owes a turn %t, opened at %q, want it as the user settled it", protocol.Deref(ended.TurnOwed), protocol.Deref(ended.TurnOpenedAt))
	}
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 400k → 30k tokens"
	})
	if got := screen.compactionLines(); len(got) != 1 {
		t.Fatalf("the chat's compaction lines are %q, want one", got)
	}
}

func phoneSees(t *testing.T, phone *testPhone, session string, state homegateway.HomeGatewaySessionState) {
	t.Helper()
	for {
		for _, s := range phone.sessions() {
			if s.ID == session && s.State == state {
				return
			}
		}
	}
}

// The fake OpenCode compacts as OpenCode 2.4.5 did when the Orchestrator probed it on 2026-12-20: in_progress, its
// summary in chunks, completed, and no usage_update after it.
func TestAnACPChatShowsItsAgentsCompactionAsOneLine(t *testing.T) {
	for _, tc := range []struct {
		after string
		line  string
	}{
		{"-", "Compacted when full · from 412k tokens"},
		{"38000", "Compacted when full · 412k → 38k tokens"},
		{"failed", "Compaction failed: " + fakeagent.ACPCompactionError},
		{"cancelled", "Compaction failed"},
	} {
		t.Run(tc.after, func(t *testing.T) {
			w := newWorld(t, fakeagent.OpenCode)
			app := w.App()
			session := acpChatFake(fakeagent.OpenCode).idle(t, w, app)
			if declared := w.AwaitACPRead("initialize").Text; !strings.Contains(declared, `"session":{"compaction":{}}`) {
				t.Fatalf("attn initialized OpenCode with the capabilities %s, want session.compaction declared", declared)
			}
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.next()
			mark := sendToChat(t, app, session, "words-1", "hello")
			if first := w.AwaitACPRead(acpPrompt).Text; !strings.Contains(first, "attn_record") {
				t.Fatalf("OpenCode's first prompt is %q, want attn's instructions", first)
			}
			turnEnded(app, session, mark)

			path, open := gate(t, "compaction")
			mark = sendToChat(t, app, session, "words-2", "compact 412000 "+tc.after+" "+path)
			w.AwaitACPRead(acpPrompt)
			testworld.AwaitSessionSince(app, mark, session, compactingSession)
			sinceStaysAtTheStart(t, w, screen, "Compacting when full…")
			open()
			if got := compactionLines(turnRows(t, app, session, mark)); strings.Join(got, "|") != tc.line {
				t.Fatalf("the chat's compaction lines are %q, want %q", got, tc.line)
			}

			sendToChat(t, app, session, "words-3", "after")
			next := w.AwaitACPRead(acpPrompt).Text
			if compacted := !strings.HasPrefix(tc.line, "Compaction failed"); strings.Contains(next, "attn_record") != compacted {
				t.Fatalf("after the compaction OpenCode's prompt is %q, want attn's instructions in front of it only when it compacted", next)
			}
		})
	}
}

// Codex takes attn's instructions with its session, so its prompt after a compaction carries none.
func TestACodexChatThatCompactsWhileIdleOpensNoTurnAndTakesNoInstructionsAfterIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app := w.App()
	session := acpChatFake(fakeagent.Codex).idle(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	start, startNow := gate(t, "start")
	end, endNow := gate(t, "end")
	mark := sendToChat(t, app, session, "words-1", "idle-compact "+start+" "+end)
	turnEnded(app, session, mark)
	settleAgentTurn(t, w, app, session)
	settled := queriedSession(t, w.Client(), session)

	compacting := len(app.Log())
	startNow()
	testworld.AwaitSessionSince(app, compacting, session, compactingSession)
	sinceStaysAtTheStart(t, w, screen, "Compacting while idle…")
	endNow()
	ended := testworld.AwaitSessionSince(app, compacting, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if protocol.Deref(ended.TurnOwed) || protocol.Deref(ended.TurnOpenedAt) != protocol.Deref(settled.TurnOpenedAt) {
		t.Fatalf("after the idle compaction the chat owes a turn %t, opened at %q, want it as the user settled it", protocol.Deref(ended.TurnOwed), protocol.Deref(ended.TurnOpenedAt))
	}
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got := screen.compactionLines(); strings.Join(got, "|") != "Compacted while idle · from 100 tokens" {
		t.Fatalf("the chat's compaction lines are %q", got)
	}
	w.AwaitACPRead(acpPrompt)
	sendToChat(t, app, session, "words-2", "after")
	if next := w.AwaitACPRead(acpPrompt).Text; next != "after" {
		t.Fatalf("after the compaction Codex's prompt is %q, want the words alone", next)
	}
}

func TestEachChatShowsItsContextWindowAndWhereItsAgentCompacts(t *testing.T) {
	for _, c := range []struct {
		agent     fakeagent.Harness
		words     string
		window    int
		threshold *int
	}{
		{fakeagent.Codex, "context 1000 258400", 258_400, protocol.Ptr(244_800)},
		{fakeagent.OpenCode, "context 1000 1000000", 1_000_000, protocol.Ptr(850_000)},
		{fakeagent.OpenCode, "context 1000 64000", 64_000, protocol.Ptr(48_000)},
		{fakeagent.Pi, fakeagent.RecordedPrompt, 272_000, protocol.Ptr(255_616)},
		{fakeagent.Agy, "Reply with exactly one word: hello", 1_048_576, nil},
	} {
		t.Run(string(c.agent)+"/"+c.words, func(t *testing.T) {
			w := newWorld(t, c.agent)
			if c.agent == fakeagent.Pi {
				w.SignInToACP(fakeagent.PiACPAgentName)
			}
			app := w.App()
			session := acpChat(t, w, app, c.agent, c.words)
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.next()
			state := screen.awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
			if *state.ContextWindow != c.window || (state.CompactThreshold == nil) != (c.threshold == nil) || (c.threshold != nil && *state.CompactThreshold != *c.threshold) {
				t.Fatalf("%s's chat shows a window of %d compacting at %v, want %d at %v", c.agent, *state.ContextWindow, state.CompactThreshold, c.window, c.threshold)
			}
		})
	}
}
