package main_test

import (
	"encoding/json"
	"errors"
	"net"
	"os"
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

func readTranscript(t *testing.T, s *testworld.Stack, args ...string) (events []transcriptEvent, cursor string) {
	t.Helper()
	read := s.Attn(append([]string{"session", "transcript"}, append(args, "--json")...)...)
	if read.Code != 0 {
		t.Fatalf("session transcript %q exited %d: %s", args, read.Code, read.Stderr)
	}
	for _, line := range strings.Split(strings.TrimSpace(read.Stdout), "\n") {
		if line == "" {
			continue
		}
		var event transcriptEvent
		if err := json.Unmarshal([]byte(line), &event); err != nil {
			t.Fatalf("session transcript --json printed %q: %v", line, err)
		}
		events = append(events, event)
	}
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
	_, cursor := readTranscript(t, s, id)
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
	_, cursor := readTranscript(t, home, id)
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
