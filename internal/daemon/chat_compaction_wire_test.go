package daemon_test

import (
	"encoding/json"
	"maps"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/setting"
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

// sinceStaysAtTheStart checks the chat shows it compacting for cause since the compaction's line was written, also once
// the clock has moved on.
func sinceStaysAtTheStart(t *testing.T, w *world, screen *chatScreen, cause protocol.ChatCompactionCause, running string) {
	t.Helper()
	compacting := screen.awaitState(statusIs(protocol.ChatStatusCompacting))
	if protocol.Deref(compacting.Compaction) != cause {
		t.Fatalf("the chat's state names the compaction's cause %q, want %q", protocol.Deref(compacting.Compaction), cause)
	}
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
	sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseFull, "Compacting when full…")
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
	sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseIdle, "Compacting while idle…")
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
			declared := w.AwaitACPRead("initialize").Text
			var capabilities struct {
				Session struct {
					Compaction json.RawMessage `json:"compaction"`
				} `json:"session"`
			}
			if err := json.Unmarshal([]byte(declared), &capabilities); err != nil || capabilities.Session.Compaction == nil {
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
			sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseFull, "Compacting when full…")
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
	sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseIdle, "Compacting while idle…")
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
		{fakeagent.Attnx, "hello", 1_050_000, protocol.Ptr(272_000)},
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

func countRows(rows []chatRow, tag string) int {
	n := 0
	for _, r := range rows {
		if r.Tag == tag {
			n++
		}
	}
	return n
}

func requireNoCompactUserRow(t *testing.T, rows []chatRow) {
	t.Helper()
	for _, r := range rows {
		if r.Tag == "user" && (strings.TrimSpace(r.Text) == "/compact" || strings.TrimSpace(r.Text) == "") {
			t.Fatalf("compaction on request wrote a user row: %+v", r)
		}
	}
}

func TestSlashCompactCompactsEveryChatWithNoUserRowAndShowsRunningThenDone(t *testing.T) {
	t.Run("claude", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		session := claudeChatFake().idle(t, w, app)
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()

		mark := sendToChat(t, app, session, "words-1", "fill the context")
		w.HeadlessTask().AnswerWithContext("filled", 400_000)
		turnEnded(app, session, mark)

		mark = sendToChat(t, app, session, "compact-1", "  /compact  ")
		task := w.HeadlessTask()
		if task.Prompt != "/compact" || task.Composed {
			t.Fatalf("Claude received %q (composed=%v), want \"/compact\" uncomposed", task.Prompt, task.Composed)
		}
		task.StartCompacting()
		compacting := testworld.AwaitSessionSince(app, mark, session, compactingSession)
		sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseRequest, "Compacting on request…")
		w.HeadlessTask().Compacted(400_000, 30_000)
		w.HeadlessTask().Answer("")
		testworld.AwaitStateAfter(app, compacting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
		requireNoCompactUserRow(t, rows)
		if got, want := compactionLines(rows), []string{"Compacted on request · 400k → 30k tokens"}; !slices.Equal(got, want) {
			t.Fatalf("Claude compaction lines are %q, want %q", got, want)
		}
		screen.awaitState(func(s protocol.ChatState) bool {
			return s.Status == protocol.ChatStatusIdle && protocol.Deref(s.Context) == 30_000
		})

		nextMark := sendToChat(t, app, session, "words-2", "still open")
		nextTask := w.HeadlessTask()
		if nextTask.Prompt != "still open" {
			t.Fatalf("next turn after /compact got %q, want \"still open\"", nextTask.Prompt)
		}
		nextTask.Answer("yes")
		turnEnded(app, session, nextMark)
	})

	for _, tc := range []struct {
		name        string
		agent       fakeagent.Harness
		signIn      string
		firstPrompt string
		nextPrompt  string
		wantLine    string
		wantAfter   *int
		wantInstr   string
	}{
		{"codex", fakeagent.Codex, "", "context 200000 258400", "after", "Compacted on request · 200k → 31k tokens", protocol.Ptr(31_000), ""},
		{"opencode", fakeagent.OpenCode, "", "context 412000 1000000", "after", "Compacted on request · from 412k tokens", nil, "attn_record"},
		{"agy", fakeagent.Agy, "", "Reply with exactly one word: hello", "List the files in this folder.", "Compacted on request · from 10k tokens", nil, ""},
		{"pi", fakeagent.Pi, fakeagent.PiACPAgentName, "context 120000 272000", "after", "Compacted on request · from 120k tokens", nil, ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, tc.agent)
			if tc.signIn != "" {
				w.SignInToACP(tc.signIn)
			}
			app := w.App()
			session := acpChat(t, w, app, tc.agent, tc.firstPrompt)
			w.AwaitACPRead(acpPrompt)
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.next()
			screen.awaitState(func(s protocol.ChatState) bool { return s.Status == protocol.ChatStatusIdle && s.Context != nil })
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			assistantsBefore := countRows(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows, "assistant")

			release := w.HoldACPCompact()
			mark := sendToChat(t, app, session, "compact-1", "/compact")
			prompt := w.AwaitACPRead(acpPrompt)
			if !slices.Equal(prompt.Blocks, []string{"/compact"}) {
				t.Fatalf("%s received session/prompt blocks %q, want only [\"/compact\"]", tc.name, prompt.Blocks)
			}
			compacting := testworld.AwaitSessionSince(app, mark, session, compactingSession)
			sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseRequest, "Compacting on request…")
			release()
			testworld.AwaitStateAfter(app, compacting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			requireNoCompactUserRow(t, rows)
			if got := countRows(rows, "assistant"); got != assistantsBefore {
				t.Fatalf("%s /compact added an assistant row (%d -> %d): %q", tc.name, assistantsBefore, got, rowTexts(rows))
			}
			if got, want := compactionLines(rows), []string{tc.wantLine}; !slices.Equal(got, want) {
				t.Fatalf("%s compaction lines are %q, want %q", tc.name, got, want)
			}
			if tc.wantAfter == nil {
				state := screen.awaitState(statusIs(protocol.ChatStatusIdle))
				if state.Context != nil {
					t.Fatalf("after %s /compact the meter shows %d, want no context until a later run reports one", tc.name, *state.Context)
				}
			} else {
				screen.awaitState(func(s protocol.ChatState) bool {
					return s.Status == protocol.ChatStatusIdle && protocol.Deref(s.Context) == *tc.wantAfter
				})
			}

			if tc.agent == fakeagent.Agy {
				setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
			}
			nextMark := sendToChat(t, app, session, "words-next", tc.nextPrompt)
			nextPrompt := w.AwaitACPRead(acpPrompt)
			if tc.wantInstr != "" && !strings.Contains(nextPrompt.Text, tc.wantInstr) {
				t.Fatalf("after %s /compact the next prompt is %q, want attn's instructions (%q) again", tc.name, nextPrompt.Text, tc.wantInstr)
			}
			if tc.wantInstr == "" && strings.Contains(nextPrompt.Text, "attn_record") {
				t.Fatalf("after %s /compact the next prompt unexpectedly carried instructions: %q", tc.name, nextPrompt.Text)
			}
			if tc.agent == fakeagent.Agy {
				allowTheWaitingCall(t, app, screen, session)
			}
			turnEnded(app, session, nextMark)
			if tc.wantAfter == nil {
				afterNext := screen.awaitState(func(s protocol.ChatState) bool { return s.Status == protocol.ChatStatusIdle && s.Context != nil })
				if afterNext.Context == nil || *afterNext.Context <= 0 {
					t.Fatalf("after %s's later run the meter still shows %v", tc.name, afterNext.Context)
				}
			}
		})
	}
}

func TestSlashCompactOnAnAttnxThatDiesInItUnderARestartedDaemonShowsOneCompaction(t *testing.T) {
	w, app, session := attnxChat(t)
	answerTo(t, app, session, "words-1", "cut")
	release := w.HoldACPCompact()
	w.AwaitACPRead(fakeagent.AttnxOpen)
	mark := sendToChat(t, app, session, "compact-1", "/compact")
	w.AwaitACPRead(fakeagent.AttnxCompact)
	testworld.AwaitSessionSince(app, mark, session, compactingSession)
	w.AwaitACPRead(fakeagent.AttnxOpen)

	w.restart()
	app = w.App()
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseRequest, "Compacting on request…")
	release()
	screen.awaitState(func(s protocol.ChatState) bool {
		return s.Status == protocol.ChatStatusIdle && protocol.Deref(s.Context) == fakeagent.AttnxCompacted
	})
	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	requireNoCompactUserRow(t, rows)
	if got, want := compactionLines(rows), []string{"Compacted on request · 272k → 20k tokens"}; !slices.Equal(got, want) || countRows(rows, "end") != 0 {
		t.Fatalf("after /compact the chat shows %q, want one line %q and no end", rowTexts(rows), want)
	}
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("after /compact the chat answered %q", got)
	}
}

func TestACompactionWhoseAttnxCannotStartAgainFailsAndTheChatGoesOnOnceItCan(t *testing.T) {
	for _, tc := range []struct {
		name, words string
		ends        int
		after       []string
	}{
		{"on request", "/compact", 0, []string{"Compaction failed: %s", "Compacted on request · 272k → 20k tokens"}},
		{"when full", "full", 1, []string{"Compacted when full · 272k → 20k tokens"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, app, session := attnxChat(t)
			turnEnded(app, session, sendToChat(t, app, session, "words-1", "cut"))
			died := w.PauseAt(pausepoint.ChatAgentEnded)
			mark := sendToChat(t, app, session, "compact-1", tc.words)
			died.Await()
			setSetting(t, app, setting.AttnxOpenAIKey.Key, "")
			died.Release()
			turnEnded(app, session, mark)

			why := "attn could not start the agent: OpenAI needs a sign-in with ChatGPT, in Settings → Chat, or an API key in " + setting.AttnxOpenAIKey.Key
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.awaitState(statusIs(protocol.ChatStatusIdle))
			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			if got, want := compactionLines(rows), []string{"Compaction failed: " + why}; !slices.Equal(got, want) || countRows(rows, "end") != tc.ends {
				t.Fatalf("without a key the chat shows %q, want one line %q and %d ends", rowTexts(rows), want, tc.ends)
			}

			setSetting(t, app, setting.AttnxOpenAIKey.Key, "sk-attnx")
			w.restart()
			app = w.App()
			screen = watchChat(t, app, session, "screen-2", nil)
			sendToChat(t, app, session, "words-2", "and now?")
			screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: and now?" })
			rows = readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			want := slices.Clone(tc.after)
			for i := range want {
				want[i] = strings.ReplaceAll(want[i], "%s", why)
			}
			if got := compactionLines(rows); !slices.Equal(got, want) {
				t.Fatalf("with a key again the chat shows %q, want the lines %q", rowTexts(rows), want)
			}
		})
	}
}

func TestSlashCompactThatFailsShowsTheAgentsMessageWithoutUserOrEndRow(t *testing.T) {
	for _, tc := range []struct {
		agent fakeagent.Harness
		read  string
		why   string
	}{
		{fakeagent.Pi, acpPrompt, "Nothing to compact (session too small)"},
		{fakeagent.Attnx, fakeagent.AttnxCompact, fakeagent.AttnxTooShort},
	} {
		t.Run(string(tc.agent), func(t *testing.T) {
			w := newWorld(t, tc.agent)
			if tc.agent == fakeagent.Pi {
				w.SignInToACP(fakeagent.PiACPAgentName)
			}
			app := w.App()
			session := acpChat(t, w, app, tc.agent, "")

			mark := sendToChat(t, app, session, "compact-1", "/compact")
			w.AwaitACPRead(tc.read)
			turnEnded(app, session, mark)

			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			requireNoCompactUserRow(t, rows)
			if got, want := compactionLines(rows), []string{"Compaction failed: " + tc.why}; !slices.Equal(got, want) {
				t.Fatalf("the failed compaction shows %q, want %q", got, want)
			}
			if countRows(rows, "end") != 0 {
				t.Fatalf("the failed /compact wrote an end row: %q", rowTexts(rows))
			}
		})
	}
}

func TestSlashCompactSentWhileARunWorksWaitsForItsEndInsteadOfSteeringIntoIt(t *testing.T) {
	t.Run("claude", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		session := claudeChatFake().idle(t, w, app)

		mark := sendToChat(t, app, session, "words-1", "long task")
		first := w.HeadlessTask()
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

		requireTalked(t, "compact while working", talkToChat(app, "compact-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "compact-1", SessionID: protocol.SessionID(session), Text: "/compact"}))
		first.AnswerWithContext("finished task", 300_000)

		compact := w.HeadlessTask()
		if compact.Prompt != "/compact" || compact.Composed || compact.Steered || compact.Priority != "" {
			t.Fatalf("after the first run ended Claude got %q (composed=%v steered=%v priority=%q), want plain \"/compact\" after the run", compact.Prompt, compact.Composed, compact.Steered, compact.Priority)
		}
		compactMark := len(app.Log())
		compact.StartCompacting()
		compacting := testworld.AwaitSessionSince(app, compactMark, session, compactingSession)
		w.HeadlessTask().Compacted(300_000, 20_000)
		w.HeadlessTask().Answer("")
		testworld.AwaitStateAfter(app, compacting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
		requireNoCompactUserRow(t, rows)
		if !slices.Contains(rowTexts(rows), "assistant: finished task") || countRows(rows, "end") != 0 {
			t.Fatalf("the in-flight Claude turn did not finish uninterrupted: %q", rowTexts(rows))
		}
		if got, want := compactionLines(rows), []string{"Compacted on request · 300k → 20k tokens"}; !slices.Equal(got, want) {
			t.Fatalf("Claude compaction lines are %q, want %q", got, want)
		}
	})

	t.Run("acp", func(t *testing.T) {
		w := newWorld(t, fakeagent.OpenCode)
		app := w.App()
		session := acpChatFake(fakeagent.OpenCode).idle(t, w, app)
		held, release := acpChatFake(fakeagent.OpenCode).held(t)

		mark := sendToChat(t, app, session, "words-1", held)
		w.AwaitACPRead(acpPrompt)
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

		releaseCompact := w.HoldACPCompact()
		compactMark := len(app.Log())
		requireTalked(t, "compact while working", talkToChat(app, "compact-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "compact-1", SessionID: protocol.SessionID(session), Text: "/compact"}))
		release()

		compact := w.AwaitACPRead(acpPrompt)
		if !slices.Equal(compact.Blocks, []string{"/compact"}) {
			t.Fatalf("after the first run ended OpenCode got blocks %q, want [\"/compact\"]", compact.Blocks)
		}
		compacting := testworld.AwaitSessionSince(app, compactMark, session, compactingSession)
		releaseCompact()
		testworld.AwaitStateAfter(app, compacting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
		rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
		requireNoCompactUserRow(t, rows)
		if !slices.Contains(rowTexts(rows), "assistant: after the gate") || countRows(rows, "end") != 0 {
			t.Fatalf("the in-flight OpenCode turn did not finish uninterrupted: %q", rowTexts(rows))
		}
		if got, want := compactionLines(rows), []string{"Compacted on request · from 100 tokens"}; !slices.Equal(got, want) {
			t.Fatalf("OpenCode compaction lines are %q, want %q", got, want)
		}
	})
}

func TestWordsSentToACompactingChatJoinTheRunThatCompactsAndWaitOutACompactionOnRequest(t *testing.T) {
	waits := func(t *testing.T, app *testworld.Peer, screen *chatScreen, session, words string) bool {
		t.Helper()
		requireTalked(t, "words while the chat compacts", talkToChat(app, words, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: words, SessionID: protocol.SessionID(session), Text: words}))
		var queued protocol.ChatQueuedInput
		screen.awaitState(func(s protocol.ChatState) bool {
			i := slices.IndexFunc(s.Inbox, func(in protocol.ChatQueuedInput) bool { return in.Text == words })
			if i >= 0 {
				queued = s.Inbox[i]
			}
			return i >= 0
		})
		return !queued.Steer
	}
	t.Run("claude compacts when full", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		session := claudeChatFake().idle(t, w, app)
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()
		mark := sendToChat(t, app, session, "words-1", "a long task")
		w.HeadlessTask().StartCompacting()
		testworld.AwaitSessionSince(app, mark, session, compactingSession)
		if waits(t, app, screen, session, "only the payment step") {
			t.Fatal("words sent while a run compacts wait for the run's end, want them in the run")
		}
		if got := w.AwaitClaudeWaiting(); got != "only the payment step" {
			t.Fatalf("the compacting Claude read %q, want the words sent to its run", got)
		}
		w.HeadlessTask().Compacted(980_009, 2_900)
		w.HeadlessTask().Answer("")
		joined := w.HeadlessTask()
		if joined.Prompt != "only the payment step" || joined.Priority != "next" {
			t.Fatalf("after the compaction Claude took %q at priority %q, want the words at next", joined.Prompt, joined.Priority)
		}
		joined.Answer("done")
	})
	t.Run("claude on request", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		session := claudeChatFake().idle(t, w, app)
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()
		mark := sendToChat(t, app, session, "compact-1", "/compact")
		w.HeadlessTask().StartCompacting()
		testworld.AwaitSessionSince(app, mark, session, compactingSession)
		if !waits(t, app, screen, session, "only the payment step") {
			t.Fatal("words sent during /compact say they steer, want them queued: there is no run to join")
		}
		w.HeadlessTask().Compacted(400_000, 30_000)
		w.HeadlessTask().Answer("")
		next := w.HeadlessTask()
		if next.Prompt != "only the payment step" || next.Priority != "" {
			t.Fatalf("after /compact Claude took %q at priority %q, want the words as a plain prompt", next.Prompt, next.Priority)
		}
		next.Answer("done")
	})
	t.Run("attnx compacts when full", func(t *testing.T) {
		w, app, session := attnxChat(t)
		turnEnded(app, session, sendToChat(t, app, session, "words-1", "hello"))
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()
		release := w.HoldACPCompact()
		mark := sendToChat(t, app, session, "words-2", "full")
		testworld.AwaitSessionSince(app, mark, session, compactingSession)
		sinceStaysAtTheStart(t, w, screen, protocol.ChatCompactionCauseFull, "Compacting when full…")
		if waits(t, app, screen, session, "only the payment step") {
			t.Fatal("words sent while a run compacts wait for the run's end, want them in the run")
		}
		if got := w.AwaitACPRead(fakeagent.AttnxSteer).Text; got != "only the payment step" {
			t.Fatalf("the compacting attnx read %q, want the words sent to its run", got)
		}
		release()
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: only the payment step" })
		if got, want := screen.compactionLines(), []string{"Compacted when full · 272k → 20k tokens"}; !slices.Equal(got, want) {
			t.Fatalf("the chat's compaction lines are %q, want %q", got, want)
		}
	})
	t.Run("attnx on request", func(t *testing.T) {
		w, app, session := attnxChat(t)
		answerTo(t, app, session, "words-1", "hello")
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()
		release := w.HoldACPCompact()
		mark := sendToChat(t, app, session, "compact-1", "/compact")
		testworld.AwaitSessionSince(app, mark, session, compactingSession)
		if !waits(t, app, screen, session, "only the payment step") {
			t.Fatal("words sent during /compact say they steer, want them queued: there is no run to join")
		}
		release()
		screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "you said: only the payment step" })
	})
	t.Run("opencode on request", func(t *testing.T) {
		w := newWorld(t, fakeagent.OpenCode)
		app := w.App()
		session := acpChatFake(fakeagent.OpenCode).idle(t, w, app)
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()
		release := w.HoldACPCompact()
		defer release()
		mark := sendToChat(t, app, session, "compact-1", "/compact")
		testworld.AwaitSessionSince(app, mark, session, compactingSession)
		if !waits(t, app, screen, session, "only the payment step") {
			t.Fatal("words sent during /compact say they steer, want them queued: there is no run to join")
		}
	})
}

func TestACompactingCloseOnAChatCompactsAndClosesCleanly(t *testing.T) {
	t.Run("claude", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		session := claudeChatFake().idle(t, w, app)

		mark := sendToChat(t, app, session, "words-1", "do the work")
		first := w.HeadlessTask()
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

		closeCompacting(t, cli, session)
		stillOpen(t, cli, session, "during the turn that ran the close")

		first.AnswerWithContext("done", 200_000)
		compact := w.HeadlessTask()
		if compact.Prompt != "/compact" {
			t.Fatalf("compacting close sent %q to Claude, want \"/compact\"", compact.Prompt)
		}
		compact.StartCompacting()
		w.HeadlessTask().Compacted(200_000, 18_000)
		w.HeadlessTask().Answer("")

		closed := awaitClosed(app, session)
		if protocol.Deref(closed.CloseReason) != compactReason {
			t.Fatalf("ledger entry = %+v, want it closed for %q", closed, compactReason)
		}
	})

	t.Run("attnx", func(t *testing.T) {
		w, app, session := attnxChat(t)
		answerTo(t, app, session, "words-1", "hello")
		closeCompacting(t, w.Client(), session)
		w.AwaitACPRead(fakeagent.AttnxCompact)
		if closed := awaitClosed(app, session); protocol.Deref(closed.CloseReason) != compactReason {
			t.Fatalf("ledger entry = %+v, want it closed for %q", closed, compactReason)
		}
	})

	t.Run("pi", func(t *testing.T) {
		w := newWorld(t, fakeagent.Pi)
		w.SignInToACP(fakeagent.PiACPAgentName)
		app, cli := w.App(), w.Client()
		session := acpChat(t, w, app, fakeagent.Pi, "context 120000 272000")
		w.AwaitACPRead(acpPrompt)
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		closeCompacting(t, cli, session)
		compact := w.AwaitACPRead(acpPrompt)
		if !slices.Equal(compact.Blocks, []string{"/compact"}) {
			t.Fatalf("compacting close sent blocks %q to Pi, want [\"/compact\"]", compact.Blocks)
		}
		closed := awaitClosed(app, session)
		if protocol.Deref(closed.CloseReason) != compactReason {
			t.Fatalf("ledger entry = %+v, want it closed for %q", closed, compactReason)
		}
	})
}

func TestStoppingAChatDuringSlashCompactCancelsIt(t *testing.T) {
	w := newWorld(t, fakeagent.OpenCode)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.OpenCode, "context 120000 1000000")
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	release := w.HoldACPCompact()
	defer release()
	mark := sendToChat(t, app, session, "compact-1", "/compact")
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSessionSince(app, mark, session, compactingSession)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	compacting := screen.awaitState(statusIs(protocol.ChatStatusCompacting))

	requireTalked(t, "stop during compact", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session), Target: compacting.StopTarget}))
	if got := w.AwaitACPRead("session/cancel").Method; got != "session/cancel" {
		t.Fatalf("stopping during /compact sent %q, want session/cancel", got)
	}
}

func TestStoppingAnAttnxChatDuringSlashCompactEndsItAndTheNextWordsAreAnswered(t *testing.T) {
	w, app, session := attnxChat(t)
	answerTo(t, app, session, "words-1", "hello")
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()
	defer w.HoldACPCompact()()
	sendToChat(t, app, session, "compact-1", "/compact")
	compacting := screen.awaitState(statusIs(protocol.ChatStatusCompacting))
	requireTalked(t, "stop during compact", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session), Target: compacting.StopTarget}))
	w.AwaitACPRead(fakeagent.AttnxStop)
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	if got, want := screen.compactionLines(), []string{"Compaction failed"}; !slices.Equal(got, want) {
		t.Fatalf("the chat's compaction lines are %q, want %q", got, want)
	}
	if got := answerTo(t, app, session, "words-2", "and now?"); got != "you said: and now?" {
		t.Fatalf("after the stopped /compact the chat answered %q", got)
	}
}

func TestSlashCompactOnClaudeWhileCatchUpIsOwedLeavesCatchUpForTheNextMessage(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	session := acpChat(t, w, app, fakeagent.Claude, "first on claude")
	w.HeadlessTask().AnswerWithContext("answered on claude", 250_000)
	idleRows(t, app, session, 0)

	switchTo(t, app, session, "switch-1", fakeagent.Codex, "gpt-6.2-astra")
	mark := sendToChat(t, app, session, "words-codex", "work on codex")
	w.AwaitACPRead(acpPrompt)
	turnEnded(app, session, mark)

	switchTo(t, app, session, "switch-2", fakeagent.Claude, "claude-opus-fake")
	mark = sendToChat(t, app, session, "compact-1", "/compact")
	compact := w.HeadlessTask()
	if compact.Prompt != "/compact" || compact.Composed {
		t.Fatalf("Claude got %q (composed=%v) while catch-up was owed, want plain \"/compact\"", compact.Prompt, compact.Composed)
	}
	compact.StartCompacting()
	w.HeadlessTask().Compacted(250_000, 15_000)
	w.HeadlessTask().Answer("")
	turnEnded(app, session, mark)

	nextMark := sendToChat(t, app, session, "words-after", "after compact")
	next := w.HeadlessTask()
	if !next.Composed || !strings.Contains(next.Prompt, "work on codex") || !strings.HasSuffix(next.Prompt, "after compact") {
		t.Fatalf("the next prompt after /compact got %q (composed=%v), want the owed catch-up from Codex", next.Prompt, next.Composed)
	}
	next.Answer("got it")
	turnEnded(app, session, nextMark)
}

func TestACodexChatCompactsInTheBackgroundOnlyWhileTheFlagIsOn(t *testing.T) {
	compacting := map[string]any{
		"features":                           map[string]any{"async_compaction": map[string]any{"enabled": true, "model_async_compact_threshold_percent": 85.0}},
		"suppress_unstable_features_warning": true,
	}
	for _, tc := range []struct {
		name       string
		on         bool
		wantConfig map[string]any
		threshold  int
	}{
		{"off", false, map[string]any{}, 244_800},
		{"on", true, compacting, 231_200},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			app := w.App()
			if tc.on {
				setSetting(t, app, "codex_chat_background_compaction_enabled", "true")
			}
			session := acpChat(t, w, app, fakeagent.Codex, "context 1000 258400")
			init := w.AwaitACPRead("initialize")
			env, _ := envEntry(init.Env, "CODEX_CONFIG")
			got := map[string]any{}
			if err := json.Unmarshal([]byte(env), &got); err != nil {
				t.Fatalf("CODEX_CONFIG=%q: %v", env, err)
			}
			maps.DeleteFunc(got, func(key string, _ any) bool { return strings.HasPrefix(key, "mcp_servers.attn.") })
			if !reflect.DeepEqual(got, tc.wantConfig) {
				t.Fatalf("with background compaction %s, Codex started with CODEX_CONFIG=%q, want %v beside attn's server", tc.name, env, tc.wantConfig)
			}
			screen := watchChat(t, app, session, "screen-1", nil)
			screen.next()
			state := screen.awaitState(func(s protocol.ChatState) bool { return s.ContextWindow != nil })
			if *state.ContextWindow != 258_400 || protocol.Deref(state.CompactThreshold) != tc.threshold {
				t.Fatalf("with background compaction %s, Codex shows a window of %d compacting at %v, want 258400 at %d", tc.name, *state.ContextWindow, state.CompactThreshold, tc.threshold)
			}
		})
	}
}

func TestAnIdleClaudeChatCompactsBeforeIts1hOr5mCacheExpiresAt200kTokensAndNotBelow(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_idle_compaction_enabled", "true")
	session := claudeChatFake().idle(t, w, app)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	mark := sendToChat(t, app, session, "under-floor", "below 200k")
	w.HeadlessTask().AnswerWithCache("short", 199_999, time.Hour)
	turnEnded(app, session, mark)
	w.advance(58 * time.Minute)

	mark = sendToChat(t, app, session, "at-floor-1h", "fill 1h")
	fill1h := w.HeadlessTask()
	if fill1h.Prompt != "fill 1h" {
		t.Fatalf("at 199,999 tokens Claude got %q instead of the next user prompt", fill1h.Prompt)
	}
	fill1h.AnswerWithCache("filled 1h", 200_000, time.Hour)
	turnEnded(app, session, mark)
	w.awaitArmed(harness.ChatCompactTimer)

	w.advance(58*time.Minute - time.Second)
	mark = sendToChat(t, app, session, "before-58m", "still before 58m")
	before58m := w.HeadlessTask()
	if before58m.Prompt != "still before 58m" {
		t.Fatalf("at 57m59s Claude got %q instead of the user message, so idle compaction fired early", before58m.Prompt)
	}
	before58m.AnswerWithCache("refreshed 1h", 200_000, time.Hour)
	turnEnded(app, session, mark)
	w.awaitArmed(harness.ChatCompactTimer)

	w.advance(58 * time.Minute)
	compact1h := w.HeadlessTask()
	if compact1h.Prompt != "/compact" || compact1h.Composed {
		t.Fatalf("at 58 minutes Claude got %q (composed=%v), want uncomposed \"/compact\"", compact1h.Prompt, compact1h.Composed)
	}
	compact1h.StartCompacting()
	w.HeadlessTask().Compacted(200_000, 15_000)
	w.HeadlessTask().Answer("")
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 200k → 15k tokens"
	})

	mark = sendToChat(t, app, session, "at-floor-5m", "fill 5m")
	w.HeadlessTask().AnswerWithCache("filled 5m", 200_000, 5*time.Minute)
	turnEnded(app, session, mark)
	w.awaitArmed(harness.ChatCompactTimer)

	w.advance(3*time.Minute - time.Second)
	mark = sendToChat(t, app, session, "before-3m", "still before 3m")
	before3m := w.HeadlessTask()
	if before3m.Prompt != "still before 3m" {
		t.Fatalf("at 2m59s on a 5m cache Claude got %q instead of the user message, so idle compaction fired early", before3m.Prompt)
	}
	before3m.AnswerWithCache("refreshed 5m", 200_000, 5*time.Minute)
	turnEnded(app, session, mark)
	w.awaitArmed(harness.ChatCompactTimer)

	w.advance(3 * time.Minute)
	compact5m := w.HeadlessTask()
	if compact5m.Prompt != "/compact" || compact5m.Composed {
		t.Fatalf("at 3 minutes on a 5m cache Claude got %q (composed=%v), want uncomposed \"/compact\"", compact5m.Prompt, compact5m.Composed)
	}
	compact5m.StartCompacting()
	w.HeadlessTask().Compacted(200_000, 12_000)
	w.HeadlessTask().Answer("")
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 200k → 12k tokens"
	})

	rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
	requireNoCompactUserRow(t, rows)
	if got, want := compactionLines(rows), []string{
		"Compacted while idle · 200k → 15k tokens",
		"Compacted while idle · 200k → 12k tokens",
	}; !slices.Equal(got, want) {
		t.Fatalf("idle compaction lines are %q, want %q", got, want)
	}
}

func TestAnIdleCompactionAfterClaudeStoppedResumesItShowsTheLineAndOpensNoTurnOrNotification(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_idle_compaction_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	session := claudeChatFake().idle(t, w, app)
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.hello(homegateway.APIVersion)
	var welcome homegateway.HomeGatewayWelcome
	phone.next("welcome", &welcome)
	screen := watchChat(t, app, session, "screen-1", nil)
	screen.next()

	mark := sendToChat(t, app, session, "words-1", "fill context")
	first := w.HeadlessTask()
	first.AnswerWithCache("done", 400_000, time.Hour)
	turnEnded(app, session, mark)
	settleAgentTurn(t, w, app, session)
	settled := queriedSession(t, w.Client(), session)

	w.awaitArmed(harness.ChatIdleTimer)
	w.awaitArmed(harness.ChatCompactTimer)
	w.advance(15 * time.Minute)
	first.AwaitExited()

	beforeCompact := len(app.Log())
	w.advance(43 * time.Minute)
	compact := w.HeadlessTask()
	if !slices.ContainsFunc(compact.Argv, func(arg string) bool { return strings.HasPrefix(arg, "--resume=fake-claude-") }) || compact.Prompt != "/compact" || compact.Composed {
		t.Fatalf("resumed idle compaction started Claude as %q with %q (composed=%v), want --resume and uncomposed \"/compact\"", compact.Argv, compact.Prompt, compact.Composed)
	}
	compact.StartCompacting()
	compacting := testworld.AwaitSessionSince(app, beforeCompact, session, compactingSession)
	phoneSees(t, phone, session, homegateway.HomeGatewaySessionStateWorking)
	w.HeadlessTask().Compacted(400_000, 30_000)
	w.HeadlessTask().Answer("")

	ended := testworld.AwaitStateAfter(app, compacting, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	phoneSees(t, phone, session, homegateway.HomeGatewaySessionStateIdle)
	screen.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 400k → 30k tokens"
	})
	if protocol.Deref(ended.TurnOwed) || protocol.Deref(ended.TurnOpenedAt) != protocol.Deref(settled.TurnOpenedAt) {
		t.Fatalf("after idle compaction the session owes a turn=%t opened_at=%q, want settled state (opened_at=%q)", protocol.Deref(ended.TurnOwed), protocol.Deref(ended.TurnOpenedAt), protocol.Deref(settled.TurnOpenedAt))
	}
	for _, raw := range app.Log()[beforeCompact:] {
		var ev struct {
			Event string `json:"event"`
		}
		if json.Unmarshal(raw, &ev) == nil && ev.Event == string(protocol.EventNotificationsUpdated) {
			t.Fatalf("idle compaction emitted unexpected notification event: %s", raw)
		}
	}

	w.awaitArmed(harness.ChatIdleTimer)
	handled := w.PassesOf(pausepoint.ChatAgentEndHandled)
	w.advance(15 * time.Minute)
	compact.AwaitExited()
	<-handled
	afterStop := queriedSession(t, w.Client(), session)
	if protocol.Deref(afterStop.TurnOwed) || protocol.Deref(afterStop.TurnOpenedAt) != protocol.Deref(settled.TurnOpenedAt) {
		t.Fatalf("stopping the resumed agent after idle compaction opened a turn: owes=%t opened_at=%q", protocol.Deref(afterStop.TurnOwed), protocol.Deref(afterStop.TurnOpenedAt))
	}
}

func TestAMessageToAClaudeChatWithAnExpiredCacheCompactsFirstUnlessNever(t *testing.T) {
	for _, tc := range []struct {
		name        string
		setting     string
		ttl         time.Duration
		pause       time.Duration
		tokens      int64
		wantCompact bool
	}{
		{"before_cache_expires 1h expired", "before_cache_expires", time.Hour, 61 * time.Minute, 300_000, true},
		{"before_cache_expires 5m expired", "before_cache_expires", 5 * time.Minute, 6 * time.Minute, 250_000, true},
		{"on_return 1h expired", "on_return", time.Hour, 61 * time.Minute, 300_000, true},
		{"on_return 5m expired", "on_return", 5 * time.Minute, 6 * time.Minute, 250_000, true},
		{"never 1h expired", "never", time.Hour, 61 * time.Minute, 300_000, false},
		{"never 5m expired", "never", 5 * time.Minute, 6 * time.Minute, 250_000, false},
		{"on_return below 200k", "on_return", 5 * time.Minute, 6 * time.Minute, 199_999, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app := w.App()
			setSetting(t, app, "chat_idle_compaction_enabled", "true")
			// Start in on_return for the before_cache_expires case so the pause passes expiry without firing the idle timer first.
			if tc.setting == "before_cache_expires" {
				setSetting(t, app, "chat_idle_compaction", "on_return")
			} else {
				setSetting(t, app, "chat_idle_compaction", tc.setting)
			}
			session := claudeChatFake().idle(t, w, app)

			mark := sendToChat(t, app, session, "words-1", "fill context")
			first := w.HeadlessTask()
			first.AnswerWithCache("filled", tc.tokens, tc.ttl)
			turnEnded(app, session, mark)

			w.advance(tc.pause)
			if tc.pause >= 15*time.Minute {
				first.AwaitExited()
			}
			if tc.setting == "before_cache_expires" {
				setSetting(t, app, "chat_idle_compaction", "before_cache_expires")
			}

			mark = sendToChat(t, app, session, "words-2", "follow up")
			if tc.wantCompact {
				compact := w.HeadlessTask()
				if compact.Prompt != "/compact" || compact.Composed {
					t.Fatalf("expected uncomposed /compact before user message, got %q (composed=%v)", compact.Prompt, compact.Composed)
				}
				compact.StartCompacting()
				w.HeadlessTask().Compacted(tc.tokens, 20_000)
				w.HeadlessTask().Answer("")
			}
			follow := w.HeadlessTask()
			if follow.Prompt != "follow up" {
				t.Fatalf("user message arrived as %q, want \"follow up\"", follow.Prompt)
			}
			follow.Answer("answered")
			turnEnded(app, session, mark)

			rows := readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows
			requireNoCompactUserRow(t, rows)
			lines := compactionLines(rows)
			if tc.wantCompact {
				if len(lines) != 1 || !strings.HasPrefix(lines[0], "Compacted before your message · ") {
					t.Fatalf("compaction lines = %q, want one starting with \"Compacted before your message · \"", lines)
				}
			} else if len(lines) != 0 {
				t.Fatalf("compaction lines = %q, want none", lines)
			}
		})
	}
}

func TestChangingTheIdleCompactionSettingTakesEffectForTheNextIdleChatWithoutRestart(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "chat_idle_compaction_enabled", "true")
	setSetting(t, app, "chat_idle_compaction", "never")

	firstChat := claudeChatFake().idle(t, w, app)
	screen1 := watchChat(t, app, firstChat, "screen-1", nil)
	screen1.next()
	mark := sendToChat(t, app, firstChat, "c1-1", "fill 1")
	w.HeadlessTask().AnswerWithCache("done 1", 250_000, 5*time.Minute)
	turnEnded(app, firstChat, mark)

	// Advance into the 2-minute lead window while set to never: nothing fires.
	// Switching to before_cache_expires without a restart immediately arms and fires (delay == 0) via SettingChanged.
	w.advance(4 * time.Minute)
	setSetting(t, app, "chat_idle_compaction", "before_cache_expires")
	compact1 := w.HeadlessTask()
	if compact1.Prompt != "/compact" || compact1.Composed {
		t.Fatalf("enabling before_cache_expires on an already-idle chat sent %q (composed=%v), want uncomposed \"/compact\"", compact1.Prompt, compact1.Composed)
	}
	compact1.StartCompacting()
	w.HeadlessTask().Compacted(250_000, 18_000)
	w.HeadlessTask().Answer("")
	screen1.awaitRow(func(r chatRow) bool {
		return r.Tag == "notice" && r.Text == "Compacted while idle · 250k → 18k tokens"
	})

	// Switching from before_cache_expires to never while a chat's timer is armed disarms it cleanly.
	secondChat := claudeChatFake().idle(t, w, app)
	mark = sendToChat(t, app, secondChat, "c2-1", "fill 2")
	w.HeadlessTask().AnswerWithCache("done 2", 250_000, 5*time.Minute)
	turnEnded(app, secondChat, mark)
	w.awaitArmed(harness.ChatCompactTimer)

	setSetting(t, app, "chat_idle_compaction", "never")
	w.advance(4 * time.Minute)
	mark = sendToChat(t, app, secondChat, "c2-2", "still awake")
	check := w.HeadlessTask()
	if check.Prompt != "still awake" {
		t.Fatalf("after switching to never, Claude received %q instead of the next user prompt", check.Prompt)
	}
	check.Answer("yes")
	turnEnded(app, secondChat, mark)
}

func TestAnACPChatAndAChatSwitchedFromClaudeToACPStayUncompacted(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	setSetting(t, app, "chat_idle_compaction_enabled", "true")

	// Plain ACP chat stays uncompacted even when above 200k tokens and past 5m/1h.
	codexChat := acpChat(t, w, app, fakeagent.Codex, "context 240000 258400")
	w.AwaitACPRead(acpPrompt)
	testworld.AwaitSession(app, codexChat, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	w.advance(61 * time.Minute)
	mark := sendToChat(t, app, codexChat, "codex-after", "plain follow up")
	if got := w.AwaitACPRead(acpPrompt).Text; got != "plain follow up" {
		t.Fatalf("plain Codex chat received %q after pause, want \"plain follow up\" without /compact", got)
	}
	turnEnded(app, codexChat, mark)

	// Switching a >=200k Claude chat whose cache expired to Codex must not send /compact to the new empty Codex session.
	switched := acpChat(t, w, app, fakeagent.Claude, "fill on claude")
	w.HeadlessTask().AnswerWithCache("filled", 300_000, 5*time.Minute)
	idleRows(t, app, switched, 0)

	switchTo(t, app, switched, "switch-1", fakeagent.Codex, "gpt-6.2-astra")
	w.advance(6 * time.Minute)
	mark = sendToChat(t, app, switched, "after-switch", "first on codex")
	got := w.AwaitACPRead(acpPrompt)
	if slices.Equal(got.Blocks, []string{"/compact"}) || !strings.HasSuffix(got.Text, "first on codex") {
		t.Fatalf("Codex after switching from an expired 300k Claude chat received blocks=%q text=%q, want the user's message with catch-up and no /compact", got.Blocks, got.Text)
	}
	turnEnded(app, switched, mark)
	if lines := compactionLines(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(switched)}).Rows); len(lines) != 0 {
		t.Fatalf("switched chat wrote compaction lines %q, want none", lines)
	}
}

func TestAStoredInputWaitingApprovalOrBackgroundTaskKeepsAnIdleClaudeChatFromCompacting(t *testing.T) {
	t.Run("stored_input", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		setSetting(t, app, "chat_idle_compaction_enabled", "true")
		session := claudeChatFake().idle(t, w, app)

		mark := sendToChat(t, app, session, "fill-1", "fill context")
		w.HeadlessTask().AnswerWithCache("filled", 250_000, 5*time.Minute)
		turnEnded(app, session, mark)
		w.awaitArmed(harness.ChatCompactTimer)

		committing := w.PauseAt(pausepoint.StreamJSONBatchCommitting)
		mark = sendToChat(t, app, session, "stored-1", "waiting message")
		committing.Await()

		setSetting(t, app, "chat_idle_compaction", "never")
		setSetting(t, app, "chat_idle_compaction", "before_cache_expires")
		w.advance(3*time.Minute + 30*time.Second)
		committing.Release()

		next := w.HeadlessTask()
		if next.Prompt != "waiting message" {
			t.Fatalf("with a stored input past the due time Claude got %q, want \"waiting message\"", next.Prompt)
		}
		next.Answer("got stored")
		turnEnded(app, session, mark)

		mark = sendToChat(t, app, session, "after-stored", "after stored")
		after := w.HeadlessTask()
		if after.Prompt != "after stored" {
			t.Fatalf("after the stored input ran Claude got %q, want \"after stored\" without an idle /compact", after.Prompt)
		}
		after.Answer("done")
		turnEnded(app, session, mark)

		if lines := compactionLines(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows); len(lines) != 0 {
			t.Fatalf("chat with a stored input wrote compaction lines %q, want none", lines)
		}
	})

	t.Run("waiting_approval", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		setSetting(t, app, "chat_idle_compaction_enabled", "true")
		session := claudeChatFake().idle(t, w, app)
		setPermissionMode(t, app, session, protocol.ChatPermissionModeAcceptEdits)
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()

		mark := sendToChat(t, app, session, "fill-1", "fill context")
		w.HeadlessTask().AnswerWithCache("filled", 250_000, 5*time.Minute)
		turnEnded(app, session, mark)
		w.awaitArmed(harness.ChatCompactTimer)

		asking := sendToChat(t, app, session, "ask-1", "run rm -rf build")
		w.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "rm -rf build"}, Reason: autoModeReason})
		call := screen.awaitRow(func(r chatRow) bool {
			return r.Tag == "call" && r.Approval != nil && r.Approval.State == "waiting"
		})
		testworld.AwaitSessionSince(app, asking, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })

		setSetting(t, app, "chat_idle_compaction", "never")
		setSetting(t, app, "chat_idle_compaction", "before_cache_expires")
		w.advance(3*time.Minute + 30*time.Second)

		requireTalked(t, "approve", approve(t, app, session, call.ID, "approve-1", "now", ""))
		perm := w.HeadlessTask()
		if !strings.HasPrefix(perm.Prompt, fakeagent.PermissionPrompt) {
			t.Fatalf("while approval waited Claude got %q, want %q", perm.Prompt, fakeagent.PermissionPrompt)
		}
		perm.Answer("cleaned")
		turnEnded(app, session, asking)

		mark = sendToChat(t, app, session, "after-approval", "continue")
		follow := w.HeadlessTask()
		if follow.Prompt != "continue" {
			t.Fatalf("after approval Claude got %q, want \"continue\" without idle /compact", follow.Prompt)
		}
		follow.Answer("done")
		turnEnded(app, session, mark)

		if lines := compactionLines(readChatRows(t, app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)}).Rows); len(lines) != 0 {
			t.Fatalf("chat with a waiting approval wrote compaction lines %q, want none", lines)
		}
	})

	t.Run("running_background_task", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app := w.App()
		setSetting(t, app, "chat_idle_compaction_enabled", "true")
		session := claudeChatFake().idle(t, w, app)
		screen := watchChat(t, app, session, "screen-1", nil)
		screen.next()

		mark := sendToChat(t, app, session, "fill-1", "start background work")
		w.HeadlessTask().AnswerWithCacheThenIdle("started bg", 250_000, 5*time.Minute, "bg-1")
		restsOnBackground(app, session, mark)

		idleTask := w.HeadlessTask()
		if idleTask.Prompt != fakeagent.IdlePrompt {
			t.Fatalf("expected fake Claude idle task %q, got %q", fakeagent.IdlePrompt, idleTask.Prompt)
		}

		setSetting(t, app, "chat_idle_compaction", "never")
		setSetting(t, app, "chat_idle_compaction", "before_cache_expires")
		w.advance(3*time.Minute + 30*time.Second)

		idleTask.SetBackgroundTasks("bg-1")
		mark = sendToChat(t, app, session, "check-bg", "check while bg runs")
		check := w.HeadlessTask()
		if check.Prompt != "check while bg runs" {
			t.Fatalf("while a background task ran past the due time Claude got %q, want \"check while bg runs\" without idle /compact", check.Prompt)
		}
		check.AnswerWithCacheThenIdle("still running bg", 250_000, 5*time.Minute, "bg-1")
		restsOnBackground(app, session, mark)

		idleTask2 := w.HeadlessTask()
		if idleTask2.Prompt != fakeagent.IdlePrompt {
			t.Fatalf("expected second fake Claude idle task %q, got %q", fakeagent.IdlePrompt, idleTask2.Prompt)
		}
		w.advance(3*time.Minute + 30*time.Second)

		idleTask2.SetBackgroundTasks()
		compact := w.HeadlessTask()
		if compact.Prompt != "/compact" || compact.Composed {
			t.Fatalf("once the background task finished Claude got %q (composed=%v), want uncomposed \"/compact\"", compact.Prompt, compact.Composed)
		}
		compact.StartCompacting()
		w.HeadlessTask().Compacted(250_000, 15_000)
		w.HeadlessTask().Answer("")
		screen.awaitRow(func(r chatRow) bool {
			return r.Tag == "notice" && r.Text == "Compacted while idle · 250k → 15k tokens"
		})
	})
}
