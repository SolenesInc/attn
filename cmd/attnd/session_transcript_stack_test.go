package main_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

type transcriptEvent struct {
	Cursor    string `json:"cursor"`
	Kind      string `json:"kind"`
	Timestamp string `json:"timestamp"`
	Text      string `json:"text"`
}

func parseTranscriptLines(t *testing.T, stdout string) []transcriptEvent {
	t.Helper()
	var events []transcriptEvent
	for _, line := range strings.Split(strings.TrimSpace(stdout), "\n") {
		if line == "" {
			continue
		}
		var event transcriptEvent
		if err := json.Unmarshal([]byte(line), &event); err != nil {
			t.Fatalf("session transcript --json printed %q: %v", line, err)
		}
		events = append(events, event)
	}
	return events
}

func readTranscript(t *testing.T, s *testworld.Stack, args ...string) (events []transcriptEvent, cursor string) {
	t.Helper()
	read := s.Attn(append([]string{"session", "transcript"}, append(args, "--json")...)...)
	if read.Code != 0 {
		t.Fatalf("session transcript %q exited %d: %s", args, read.Code, read.Stderr)
	}
	events = parseTranscriptLines(t, read.Stdout)
	_, cursor, _ = strings.Cut(strings.TrimSpace(read.Stderr), "cursor: ")
	return events, cursor
}

func converse(app *testworld.Peer, agent *fakeagent.Run, id, prompt, reply string) {
	app.T.Helper()
	app.TypeLine(id, prompt)
	agent.Prompted()
	agent.Reply(reply + " <!-- attn:state=idle -->")
	testworld.AwaitSession(app, id, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
}

func TestSessionTranscriptCLIPagesNewestFirstSearchesAndShowsChatCompaction(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, fakeagent.Codex))
	s.Start()
	app := s.App()
	if r := s.Attn("settings", "set", "chat_agents_enabled", "true"); r.Code != 0 {
		t.Fatalf("enable chat_agents_enabled: %+v", r)
	}

	// Terminal session with > 200 events.
	termID := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	claude := s.Launched(termID)
	converse(app, claude, termID, "EarlyCLIAlpha prompt", "EarlyCLIAlpha reply")

	paths, err := filepath.Glob(filepath.Join(s.Dir, "toolhome", ".claude", "projects", "*", claude.ConversationID+".jsonl"))
	if err != nil || len(paths) != 1 {
		t.Fatalf("locate Claude transcript: %v, %v", paths, err)
	}
	f, err := os.OpenFile(paths[0], os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	for i := 1; i <= 105; i++ {
		_, _ = fmt.Fprintf(f, `{"timestamp":"2026-07-19T11:%02d:%02dZ","type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"text","text":"filler prompt %d"}]}}`+"\n", i/60, i%60, i)
		_, _ = fmt.Fprintf(f, `{"timestamp":"2026-07-19T11:%02d:%02dZ","type":"assistant","message":{"content":[{"type":"text","text":"filler reply %d"}]}}`+"\n", i/60, i%60, i)
	}
	_, _ = fmt.Fprintln(f, `{"timestamp":"2026-07-19T11:59:00Z","type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"text","text":"LateCLIAlpha prompt"}]}}`)
	_, _ = fmt.Fprintln(f, `{"timestamp":"2026-07-19T11:59:01Z","type":"assistant","message":{"content":[{"type":"text","text":"LateCLIAlpha reply"}]}}`)
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}

	// Default CLI read: newest first, one page of 200, writes before: <cursor> on stderr.
	p1 := s.Attn("session", "transcript", termID, "--json")
	if p1.Code != 0 {
		t.Fatalf("CLI page 1 failed: %+v", p1)
	}
	e1 := parseTranscriptLines(t, p1.Stdout)
	beforeCursor, hasBefore := strings.CutPrefix(strings.TrimSpace(p1.Stderr), "before: ")
	if len(e1) != 200 || e1[0].Text != "LateCLIAlpha reply" || !hasBefore || beforeCursor == "" {
		t.Fatalf("CLI page 1 = (len=%d first=%q stderr=%q), want 200 events newest first with before: cursor", len(e1), e1[0].Text, p1.Stderr)
	}

	// --before pages older until at_start (no before: on stderr).
	p2 := s.Attn("session", "transcript", termID, "--before", beforeCursor, "--json")
	if p2.Code != 0 {
		t.Fatalf("CLI page 2 failed: %+v", p2)
	}
	e2 := parseTranscriptLines(t, p2.Stdout)
	if len(e2) != 14 || e2[len(e2)-1].Text != "EarlyCLIAlpha prompt" || strings.TrimSpace(p2.Stderr) != "" {
		t.Fatalf("CLI page 2 = (len=%d oldest=%q stderr=%q), want 14 events ending at EarlyCLIAlpha prompt with empty stderr", len(e2), e2[len(e2)-1].Text, p2.Stderr)
	}

	// --after start loops forward oldest first across all pages and writes cursor: on stderr.
	fwdEvents, fwdCursor := readTranscript(t, s, termID, "--after", "start")
	if len(fwdEvents) != 214 || fwdEvents[0].Text != "EarlyCLIAlpha prompt" || fwdEvents[len(fwdEvents)-1].Text != "LateCLIAlpha reply" || fwdCursor == "" {
		t.Fatalf("CLI --after start = (len=%d first=%q last=%q cursor=%q)", len(fwdEvents), fwdEvents[0].Text, fwdEvents[len(fwdEvents)-1].Text, fwdCursor)
	}

	// --query reaches pages older than the first, case-insensitively, newest first, and omitting <id> inside a session reads its own transcript.
	own := s.Run(testworld.Invocation{Session: termID, Args: []string{"session", "transcript", "--query", "clialpha", "--json"}})
	if own.Code != 0 {
		t.Fatalf("CLI own session query failed: %+v", own)
	}
	qEvents := parseTranscriptLines(t, own.Stdout)
	if len(qEvents) != 4 || qEvents[0].Text != "LateCLIAlpha reply" || qEvents[3].Text != "EarlyCLIAlpha prompt" {
		t.Fatalf("CLI own query = %+v, want 4 CLIAlpha events newest first", qEvents)
	}

	// Omitting <id> outside a session, or combining --before with --after or --follow, exits 2.
	if noID := s.Attn("session", "transcript"); noID.Code != 2 || strings.Contains(noID.Stderr, "{id}") || !strings.Contains(noID.Stderr, "pass <id>") {
		t.Fatalf("CLI without id or session = (code=%d stderr=%q), want exit 2 naming <id> without raw {id}", noID.Code, noID.Stderr)
	}
	if both := s.Attn("session", "transcript", termID, "--before", beforeCursor, "--after", "start"); both.Code != 2 {
		t.Fatalf("CLI --before + --after = (code=%d stderr=%q), want exit 2", both.Code, both.Stderr)
	}
	if followBefore := s.Attn("session", "transcript", termID, "--before", beforeCursor, "--follow"); followBefore.Code != 2 {
		t.Fatalf("CLI --before + --follow = (code=%d stderr=%q), want exit 2", followBefore.Code, followBefore.Stderr)
	}

	// Chat session (Codex ACP) with compaction + > 200 events over CLI.
	chatID := s.Spawn(app, fakeagent.Codex, s.Path("chat"), inChat, func(m *protocol.SpawnSessionMessage) {
		m.InitialPrompt = protocol.Ptr("early ChatCLIAlpha")
	})
	testworld.AwaitSession(app, chatID, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	sendChat := func(reqID, text string) {
		t.Helper()
		mark := len(app.Log())
		r := testworld.Request(app, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: reqID, SessionID: protocol.SessionID(chatID), Text: text}, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == reqID })
		if !r.Success {
			t.Fatalf("chat_send %q failed: %s", text, protocol.Deref(r.Error))
		}
		working := testworld.AwaitSessionSince(app, mark, chatID, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
		testworld.AwaitStateAfter(app, working, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	}
	sendChat("chat-compact", "compact 244800 31000")
	sendChat("chat-calls", "call 110")
	sendChat("chat-late", "late ChatCLIAlpha")

	cp1 := s.Attn("session", "transcript", chatID, "--json")
	if cp1.Code != 0 {
		t.Fatalf("chat CLI page 1 failed: %+v", cp1)
	}
	ce1 := parseTranscriptLines(t, cp1.Stdout)
	chatBefore, hasChatBefore := strings.CutPrefix(strings.TrimSpace(cp1.Stderr), "before: ")
	if len(ce1) != 200 || ce1[0].Text != "you said: late ChatCLIAlpha" || !hasChatBefore || chatBefore == "" {
		t.Fatalf("chat CLI page 1 = (len=%d first=%q stderr=%q)", len(ce1), ce1[0].Text, cp1.Stderr)
	}
	cp2 := s.Attn("session", "transcript", chatID, "--before", chatBefore, "--json")
	if cp2.Code != 0 {
		t.Fatalf("chat CLI page 2 failed: %+v", cp2)
	}
	ce2 := parseTranscriptLines(t, cp2.Stdout)
	if ce2[len(ce2)-1].Text != "early ChatCLIAlpha" || strings.TrimSpace(cp2.Stderr) != "" {
		t.Fatalf("chat CLI page 2 = (len=%d oldest=%q stderr=%q)", len(ce2), ce2[len(ce2)-1].Text, cp2.Stderr)
	}
	chatFwd, chatCursor := readTranscript(t, s, chatID, "--after", "start")
	if chatFwd[0].Text != "early ChatCLIAlpha" || chatFwd[len(chatFwd)-1].Text != "you said: late ChatCLIAlpha" || chatCursor == "" {
		t.Fatalf("chat CLI --after start = (len=%d first=%q last=%q cursor=%q)", len(chatFwd), chatFwd[0].Text, chatFwd[len(chatFwd)-1].Text, chatCursor)
	}

	// Compaction event via CLI (--query reaching past page 1, in both JSON and text output).
	compJSON := s.Attn("session", "transcript", chatID, "--query", "245k", "--json")
	if compJSON.Code != 0 {
		t.Fatalf("chat CLI compaction query --json failed: %+v", compJSON)
	}
	compEvents := parseTranscriptLines(t, compJSON.Stdout)
	if len(compEvents) != 1 || compEvents[0].Kind != "compaction" || compEvents[0].Text != "Compacted when full · 245k → 31k tokens" {
		t.Fatalf("chat CLI compaction JSON = %+v", compEvents)
	}
	compText := s.Attn("session", "transcript", chatID, "--query", "245k")
	if compText.Code != 0 || !strings.Contains(compText.Stdout, "COMPACTION") || !strings.Contains(compText.Stdout, "Compacted when full · 245k → 31k tokens") {
		t.Fatalf("chat CLI compaction text = (code=%d stdout=%q stderr=%q)", compText.Code, compText.Stdout, compText.Stderr)
	}
}

func TestSessionTranscriptFollowKeepsReadingAcrossADaemonRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	id := s.Spawn(app, fakeagent.Claude, s.Path("shop"))
	claude := s.Launched(id)
	converse(app, claude, id, "add a discount field", "Added the field.")

	follow := s.Launch(testworld.Invocation{Args: []string{"session", "transcript", id, "--follow"}})
	follow.AwaitStdout("Added the field.")
	s.Stop()
	if err := os.Remove(s.Socket); err != nil && !errors.Is(err, os.ErrNotExist) {
		t.Fatal(err)
	}
	lost, err := net.Listen("unix", s.Socket)
	if err != nil {
		t.Fatal(err)
	}
	dropped, err := lost.Accept()
	if err != nil {
		t.Fatal(err)
	}
	dropped.Close()
	lost.Close()
	s.Start()
	app = s.App()
	converse(app, claude, id, "and apply it after tax", "Applied after tax.")
	follow.AwaitStdout("Applied after tax.")
	_, cursor := readTranscript(t, s, id, "--after", "start")
	if stopped := follow.Interrupt(); stopped.Code != 0 || !strings.Contains(stopped.Stderr, "cursor: "+cursor) {
		t.Errorf("--follow interrupted after a restart exited %d with stderr %q, want the cursor %s of the last page it printed", stopped.Code, stopped.Stderr, cursor)
	}
}

func TestSessionTranscriptFollowOnAnOutpostKeepsReadingAcrossAHomeRestart(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	homeAway := outpost.PauseAt(pausepoint.HomeForwardFailed)
	pair.Start()
	app := pair.App
	id := home.Spawn(app, fakeagent.Claude, home.Path("shop"))
	claude := home.Launched(id)
	converse(app, claude, id, "add a discount field", "Added the field.")

	follow := outpost.Launch(testworld.Invocation{Args: []string{"session", "transcript", id, "--follow"}})
	follow.AwaitStdout("Added the field.")
	home.Stop()
	homeAway.Await()
	homeAway.Release()
	name, err := os.Hostname()
	if err != nil {
		t.Fatal(err)
	}
	once := outpost.Attn("session", "transcript", id)
	if refused := strings.TrimSpace(once.Stderr); once.Code != 1 || refused != name+" is unreachable; this needs it now" {
		t.Errorf("session transcript without --follow on the outpost with the home away exited %d with stderr %q, want the refusal naming %s", once.Code, once.Stderr, name)
	}
	t.Logf("without --follow, the home away: %q", once.Stderr)

	home.Start()
	app = home.App()
	outpostStateOnConnect(app, "outpost", protocol.OutpostStateConnected)
	converse(app, claude, id, "and apply it after tax", "Applied after tax.")
	follow.AwaitStdout("Applied after tax.")
	_, cursor := readTranscript(t, home, id, "--after", "start")
	stopped := follow.Interrupt()
	if stopped.Code != 0 || !strings.Contains(stopped.Stderr, "cursor: "+cursor) {
		t.Errorf("--follow on the outpost interrupted after the home restarted exited %d with stderr %q, want the cursor %s of the last page it printed", stopped.Code, stopped.Stderr, cursor)
	}
	for _, reply := range []string{"Added the field.", "Applied after tax."} {
		if printed := strings.Count(stopped.Stdout, reply); printed != 1 {
			t.Errorf("--follow on the outpost printed %q %d times across the home's restart, want once: %q", reply, printed, stopped.Stdout)
		}
	}
}
