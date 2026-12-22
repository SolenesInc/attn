package daemon_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASessionsTranscriptIsReadableWithSecretsRedacted(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	cli := w.Client()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	claude := w.Launched(session)
	app.TypeLine(session, "deploy with token=do-not-leak")
	claude.Prompted()
	claude.Reply("Deployed. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	read, err := cli.SessionTranscript(session, "")
	if err != nil {
		t.Fatalf("read the transcript: %v", err)
	}
	var texts []string
	for _, event := range read.Events {
		texts = append(texts, event.Kind+": "+protocol.Deref(event.Text))
	}
	if len(texts) != 2 || !strings.HasPrefix(texts[0], "assistant: Deployed.") || !strings.HasPrefix(texts[1], "user: deploy with token=[REDACTED]") ||
		!read.AtEnd || !protocol.Deref(read.AtStart) || read.NextCursor == "" {
		t.Fatalf("transcript = %q (at end %v, at start %v, cursor %q), want the reply then the redacted prompt with a cursor", texts, read.AtEnd, protocol.Deref(read.AtStart), read.NextCursor)
	}
	if strings.Contains(strings.Join(texts, "\n"), "do-not-leak") {
		t.Errorf("the transcript leaked the secret: %q", texts)
	}

	resumed, err := cli.SessionTranscript(session, read.NextCursor)
	if err != nil {
		t.Fatalf("read from the cursor: %v", err)
	}
	if len(resumed.Events) != 0 || !resumed.AtEnd {
		t.Errorf("reading from the end cursor returned %+v, want nothing new", resumed)
	}

	if _, err := cli.SessionTranscript("no-such-session", ""); client.ErrorCode(err) != "session_not_found" {
		t.Errorf("an unknown session's transcript answered %v, want session_not_found", err)
	}
}

func mcpTranscript(t *testing.T, agent agentToolsCaller, args map[string]any) protocol.SessionTranscriptResult {
	t.Helper()
	res, err := agent.call(t, "session_transcript", args)
	if err != nil {
		t.Fatalf("MCP session_transcript(%v): %v", args, err)
	}
	if res.IsError {
		t.Fatalf("MCP session_transcript(%v) refused: %s", args, resultText(res))
	}
	var out protocol.SessionTranscriptResult
	if err := json.Unmarshal([]byte(resultText(res)), &out); err != nil {
		t.Fatalf("decode MCP session_transcript(%v) = %q: %v", args, resultText(res), err)
	}
	return out
}

func TestSessionTranscriptPagesNewestFirstSearchesAndReadsOwnSessionOverMCP(t *testing.T) {
	t.Run("terminal session", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		dir := w.Path("shop")
		session := w.Spawn(app, fakeagent.Claude, dir)
		claude := w.Launched(session)
		app.TypeLine(session, "EarlyAlphaToken token=do-not-leak")
		claude.Prompted()
		claude.Reply("First reply. <!-- attn:state=idle -->")
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

		tr := fakeagent.WriteClaudeTranscript(t, w.wall, dir, claude.ConversationID)
		for i := 1; i <= 105; i++ {
			tr.Prompt(fmt.Sprintf("turn %d prompt", i))
			tr.Answer(fmt.Sprintf("turn %d answer", i))
		}
		tr.Prompt("LateAlphaToken prompt")
		tr.Answer("LateAlphaToken reply")

		agent := agentToolsCaller{w: w, bearer: terminalCredential(t, w, app.Terminal(session))}

		// Omitting id reads the caller's own session, newest first, one page of 200.
		page1 := mcpTranscript(t, agent, map[string]any{})
		if string(page1.SessionID) != session || len(page1.Events) != 200 || !page1.AtEnd || protocol.Deref(page1.AtStart) || protocol.Deref(page1.BeforeCursor) == "" || page1.NextCursor == "" {
			t.Fatalf("terminal page 1 = (session=%s len=%d atEnd=%v atStart=%v before=%q next=%q)", page1.SessionID, len(page1.Events), page1.AtEnd, protocol.Deref(page1.AtStart), protocol.Deref(page1.BeforeCursor), page1.NextCursor)
		}
		if protocol.Deref(page1.Events[0].Text) != "LateAlphaToken reply" {
			t.Fatalf("newest event = %q, want LateAlphaToken reply", protocol.Deref(page1.Events[0].Text))
		}

		// Paging older with before_cursor reaches at_start and recovers turn 0.
		page2 := mcpTranscript(t, agent, map[string]any{"before": protocol.Deref(page1.BeforeCursor)})
		if !protocol.Deref(page2.AtStart) || protocol.Deref(page2.BeforeCursor) != "" || len(page2.Events) != 14 {
			t.Fatalf("terminal page 2 = (len=%d atStart=%v before=%q), want 14 events at start", len(page2.Events), protocol.Deref(page2.AtStart), protocol.Deref(page2.BeforeCursor))
		}
		if oldest := protocol.Deref(page2.Events[len(page2.Events)-1].Text); !strings.HasPrefix(oldest, "EarlyAlphaToken token=[REDACTED]") {
			t.Fatalf("oldest event = %q, want redacted EarlyAlphaToken", oldest)
		}

		// after "start" reads forward oldest first from the first event.
		fwd1 := mcpTranscript(t, agent, map[string]any{"after": "start"})
		if len(fwd1.Events) != 200 || fwd1.AtEnd || !strings.HasPrefix(protocol.Deref(fwd1.Events[0].Text), "EarlyAlphaToken token=[REDACTED]") {
			t.Fatalf("forward page 1 = (len=%d atEnd=%v first=%q)", len(fwd1.Events), fwd1.AtEnd, protocol.Deref(fwd1.Events[0].Text))
		}
		fwd2 := mcpTranscript(t, agent, map[string]any{"after": fwd1.NextCursor})
		if len(fwd2.Events) != 14 || !fwd2.AtEnd || protocol.Deref(fwd2.Events[len(fwd2.Events)-1].Text) != "LateAlphaToken reply" {
			t.Fatalf("forward page 2 = (len=%d atEnd=%v last=%q)", len(fwd2.Events), fwd2.AtEnd, protocol.Deref(fwd2.Events[len(fwd2.Events)-1].Text))
		}

		// Case-insensitive query reaches pages older than the first, newest first, and never matches redacted secrets.
		found := mcpTranscript(t, agent, map[string]any{"query": "alphatoken"})
		wantFound := []string{"LateAlphaToken reply", "LateAlphaToken prompt", "EarlyAlphaToken token=[REDACTED]"}
		var gotFound []string
		for _, e := range found.Events {
			gotFound = append(gotFound, protocol.Deref(e.Text))
		}
		if !slices.Equal(gotFound, wantFound) || !protocol.Deref(found.AtStart) {
			t.Fatalf("query alphatoken = %q (atStart=%v), want %q at start", gotFound, protocol.Deref(found.AtStart), wantFound)
		}
		if secret := mcpTranscript(t, agent, map[string]any{"query": "do-not-leak"}); len(secret.Events) != 0 {
			t.Fatalf("query matched redacted secret: %+v", secret.Events)
		}

		// before and after together are refused.
		if refused, err := agent.call(t, "session_transcript", map[string]any{"before": protocol.Deref(page1.BeforeCursor), "after": "start"}); err != nil || !refused.IsError {
			t.Fatalf("before+after = (%+v, %v), want refusal", refused, err)
		}

		// Omitting id with no session is refused with a fix naming id.
		var empty protocol.SessionTranscriptResult
		err := cli.RunCommand("session transcript", "", map[string]any{}, &empty)
		if client.ErrorCode(err) != "no_session" || !strings.Contains(err.Error(), "id") {
			t.Fatalf("session transcript without id or session = %v, want no_session naming id", err)
		}
	})

	t.Run("ACP chat with paging, query, own-session MCP and compaction", func(t *testing.T) {
		w := newWorld(t, fakeagent.Codex)
		app := w.App()
		session := acpChat(t, w, app, fakeagent.Codex, "early NeedleAlpha")
		opened := w.AwaitACPRead(acpNew)
		server := attnServerOf(t, opened)
		idleRows(t, app, session, 0)

		sending := len(app.Log())
		requireTalked(t, "compact", talkToChat(app, "c1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "c1", SessionID: protocol.SessionID(session), Text: "compact 244800 31000"}))
		turnEnded(app, session, sending)

		sending = len(app.Log())
		requireTalked(t, "calls", talkToChat(app, "c2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "c2", SessionID: protocol.SessionID(session), Text: "call 110"}))
		turnEnded(app, session, sending)

		sending = len(app.Log())
		requireTalked(t, "late", talkToChat(app, "c3", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "c3", SessionID: protocol.SessionID(session), Text: "late NeedleAlpha"}))
		turnEnded(app, session, sending)

		agent := agentToolsCaller{w: w, bearer: bearerOf(server), endpoint: server.URL}

		// Default read omits id, returns newest 200 events newest first, with before_cursor.
		page1 := mcpTranscript(t, agent, map[string]any{})
		if string(page1.SessionID) != session || len(page1.Events) != 200 || !page1.AtEnd || protocol.Deref(page1.AtStart) || protocol.Deref(page1.BeforeCursor) == "" {
			t.Fatalf("chat page 1 = (session=%s len=%d atEnd=%v atStart=%v before=%q)", page1.SessionID, len(page1.Events), page1.AtEnd, protocol.Deref(page1.AtStart), protocol.Deref(page1.BeforeCursor))
		}
		if protocol.Deref(page1.Events[0].Text) != "you said: late NeedleAlpha" {
			t.Fatalf("newest chat event = %q, want you said: late NeedleAlpha", protocol.Deref(page1.Events[0].Text))
		}

		// Paging older with before_cursor reaches at_start, recovering the compaction and early prompt.
		page2 := mcpTranscript(t, agent, map[string]any{"before": protocol.Deref(page1.BeforeCursor)})
		if !protocol.Deref(page2.AtStart) || protocol.Deref(page2.BeforeCursor) != "" {
			t.Fatalf("chat page 2 = (len=%d atStart=%v before=%q), want at start", len(page2.Events), protocol.Deref(page2.AtStart), protocol.Deref(page2.BeforeCursor))
		}
		if oldest := protocol.Deref(page2.Events[len(page2.Events)-1].Text); oldest != "early NeedleAlpha" {
			t.Fatalf("oldest chat event = %q, want early NeedleAlpha", oldest)
		}

		// after "start" reads forward oldest first through next_cursor to at_end.
		fwd1 := mcpTranscript(t, agent, map[string]any{"after": "start"})
		if len(fwd1.Events) != 200 || fwd1.AtEnd || protocol.Deref(fwd1.Events[0].Text) != "early NeedleAlpha" {
			t.Fatalf("chat forward page 1 = (len=%d atEnd=%v first=%q)", len(fwd1.Events), fwd1.AtEnd, protocol.Deref(fwd1.Events[0].Text))
		}
		fwd2 := mcpTranscript(t, agent, map[string]any{"after": fwd1.NextCursor})
		if !fwd2.AtEnd || protocol.Deref(fwd2.Events[len(fwd2.Events)-1].Text) != "you said: late NeedleAlpha" {
			t.Fatalf("chat forward page 2 = (len=%d atEnd=%v last=%q)", len(fwd2.Events), fwd2.AtEnd, protocol.Deref(fwd2.Events[len(fwd2.Events)-1].Text))
		}

		// Query reaches events older than the first page, case-insensitively, newest first.
		found := mcpTranscript(t, agent, map[string]any{"query": "needlealpha"})
		wantFound := []string{"you said: late NeedleAlpha", "late NeedleAlpha", "you said: early NeedleAlpha", "early NeedleAlpha"}
		var gotFound []string
		for _, e := range found.Events {
			gotFound = append(gotFound, protocol.Deref(e.Text))
		}
		if !slices.Equal(gotFound, wantFound) || !protocol.Deref(found.AtStart) {
			t.Fatalf("chat query needlealpha = %q (atStart=%v), want %q", gotFound, protocol.Deref(found.AtStart), wantFound)
		}

		// Compaction appears as kind "compaction" with its line text, and query finds it across pages.
		compacted := mcpTranscript(t, agent, map[string]any{"query": "245K"})
		if len(compacted.Events) != 1 || compacted.Events[0].Kind != "compaction" || protocol.Deref(compacted.Events[0].Text) != "Compacted when full · 245k → 31k tokens" {
			t.Fatalf("chat compaction query = %+v, want one compaction event with its line", compacted.Events)
		}
	})

	t.Run("Claude chat compaction shows as compaction event with its line", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		app, cli := w.App(), w.Client()
		session := claudeChatFake().idle(t, w, app)

		mark := sendToChat(t, app, session, "w1", "before compact")
		w.HeadlessTask().AnswerWithContext("filled", 980_009)
		turnEnded(app, session, mark)

		mark = sendToChat(t, app, session, "w2", "trigger compact")
		w.HeadlessTask().StartCompacting()
		testworld.AwaitSessionSince(app, mark, session, compactingSession)
		w.HeadlessTask().Compacted(980_009, 2_900)
		w.HeadlessTask().Answer("after compact")
		turnEnded(app, session, mark)

		read, err := cli.SessionTranscript(session, "")
		if err != nil {
			t.Fatalf("read Claude chat transcript: %v", err)
		}
		want := []string{
			"assistant: after compact",
			"compaction: Compacted when full · 980k → 2.9k tokens",
			"user: trigger compact",
			"assistant: filled",
			"user: before compact",
		}
		if got := transcriptTexts(read.Events); !slices.Equal(got, want) || !protocol.Deref(read.AtStart) {
			t.Fatalf("Claude chat transcript = %q (atStart=%v), want %q", got, protocol.Deref(read.AtStart), want)
		}
	})
}
