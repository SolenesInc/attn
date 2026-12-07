package main_test

import (
	"encoding/base64"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/ghosttyvt"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
	"github.com/victorarias/attn/internal/testworld"
)

func TestTerminalTextSurvivesAnUpgrade(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Vars = append(s.Vars, "SHELL=/bin/bash")
	current := testworld.AttnBinaryWithSnapshotFormat(t, "current")
	next := testworld.AttnBinaryWithSnapshotFormat(t, "next")
	hostBuild := func(format string) []string {
		return []string{"ATTN_PTY_HOST_BINARY=" + ptyhosttest.Variant(t, format)}
	}
	s.StartBinary(current, hostBuild("current")...)
	app := s.App()
	caller := s.Spawn(app, fakeagent.Claude, s.Path("upgrade"))
	s.Launched(caller)
	run := func(args ...string) testworld.Result {
		return s.Run(testworld.Invocation{Binary: current, Session: caller, Args: append([]string{"terminal"}, args...)})
	}
	got := run("open", "--json", "--", "printf 'upgrade-%s' ready")
	if got.Code != 0 {
		t.Fatal(got)
	}
	var opened protocol.TerminalOpenResult
	got.JSON(t, &opened)
	app.AwaitScreen(string(opened.SessionID), "upgrade-ready")
	if got := run("wait", string(opened.TerminalID), "--until", "prompt"); got.Code != 0 {
		t.Fatal(got)
	}
	output := strings.Repeat("0", 81)
	got = run("run", string(opened.TerminalID), "printf '%081d' 0; printf '\\033[?7l'", "--wait")
	if got.Code != 0 || strings.TrimSpace(got.Stdout) != output {
		t.Fatalf("before upgrade: %+v", got)
	}
	s.Stop()
	s.StartBinary(next, hostBuild("next")...)
	app = s.App()
	terminal := app.Terminal(string(opened.SessionID))
	for _, session := range app.Initial.Sessions {
		if session.ID == opened.SessionID && session.TerminalBuildStale != nil {
			testworld.AwaitSession(app, string(opened.SessionID), func(x protocol.Session) bool { return x.TerminalBuildStale == nil })
		}
	}
	attached := testworld.Request(app, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)}, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal })
	if attached.Snapshot == nil || protocol.Deref(attached.Snapshot.Format) != "next" {
		testworld.AwaitEvent(app, "the old terminal stream to end at handover", func(e protocol.WebSocketEvent) bool {
			return e.Event == protocol.EventPtyDesync && protocol.Deref(e.ID) == terminal
		})
		attached = testworld.Request(app, protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: protocol.TerminalID(terminal)}, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return string(r.ID) == terminal })
	}
	if attached.Snapshot == nil || protocol.Deref(attached.Snapshot.Format) != "next" {
		format := "none"
		if attached.Snapshot != nil {
			format = protocol.Deref(attached.Snapshot.Format)
		}
		t.Fatalf("worker snapshot format = %s, want next", format)
	}
	payload, err := base64.StdEncoding.DecodeString(attached.Snapshot.SnapshotB64)
	if err != nil {
		t.Fatal(err)
	}
	restored, err := ghosttyvt.Restore(payload, ghosttyvt.Options{})
	if err != nil {
		t.Fatal(err)
	}
	defer restored.Close()
	restored.Write([]byte("\x1b[1;1H" + strings.Repeat("x", 81)))
	if _, row := restored.CursorPos(); row != 0 {
		t.Fatalf("the adopted terminal wraps onto row %d; wraparound was disabled before upgrade", row)
	}
	got = s.Run(testworld.Invocation{Binary: next, Session: caller, Args: []string{"terminal", "read", string(opened.SessionID), "--last"}})
	if got.Code != 0 || strings.TrimSpace(got.Stdout) != output {
		t.Fatalf("after upgrade: %+v", got)
	}
}
