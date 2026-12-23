package main_test

import (
	"io"
	"net"
	"os"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/testworld"
)

// socketCommandRead is a pause point of the Rust daemon only: it holds a command the daemon has read and not answered.
const socketCommandRead = "socket-command-read"

func TestAStopLetsASocketCommandItAcceptedFinishAndAnswer(t *testing.T) {
	if os.Getenv("ATTN_TRIAL_DRAINS") == "" {
		t.Skip("needs the Rust daemon built with TRIAL_DRAIN_REPORT: Go's attnd ends at once on SIGTERM")
	}
	s := testworld.NewStack(t)
	running := s.PauseAt(socketCommandRead)
	s.Start()
	dial := func() net.Conn {
		conn, err := net.Dial("unix", s.Socket)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { conn.Close() })
		if err := conn.SetDeadline(time.Now().Add(fakeagent.HangGuard)); err != nil {
			t.Fatal(err)
		}
		return conn
	}
	unsent, asked := dial(), dial()
	if _, err := io.WriteString(asked, "{\"cmd\":\"query\"}\n"); err != nil {
		t.Fatal(err)
	}
	running.Await()

	s.Signal(syscall.SIGTERM)
	refused, err := io.ReadAll(unsent)
	if err != nil || !strings.Contains(string(refused), "the daemon is stopping; retry once it is back") {
		t.Errorf("a connection that had sent no command read %q (%v) at the stop, want the refusal", refused, err)
	}
	running.Release()
	answer, err := io.ReadAll(asked)
	if err != nil || !strings.Contains(string(answer), "\"ok\":true") {
		t.Errorf("the command that was running at the stop answered %q (%v), want its result", answer, err)
	}
	s.AwaitStopped()
}
