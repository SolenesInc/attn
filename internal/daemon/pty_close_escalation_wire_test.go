package daemon_test

import (
	"io"
	"os"
	"path/filepath"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/pty"
)

func TestClosingAPaneEndsItsProcessWhateverSignalsItIgnores(t *testing.T) {
	inProcess(t, needsSteppedClock)
	w := newWorld(t)
	app := w.App()
	cwd := w.Path("shop")
	programs := map[string]string{
		"ignores SIGTERM":                 `trap "" TERM`,
		"exits cleanly on SIGHUP":         `trap "" TERM; trap "echo cleanly >&3; exit 0" HUP`,
		"ignores both SIGTERM and SIGHUP": `trap "" TERM HUP`,
	}
	type ended struct {
		said []byte
		err  error
	}
	gone := map[string]chan ended{}
	sessions := map[string]string{}
	for name, traps := range programs {
		result, _, _ := w.RequestSpawn(app, shellHarness, cwd)
		sessions[name] = string(result.ID)
		if !result.Success {
			t.Fatalf("spawn for %q failed: %s", name, protocol.Deref(result.Error))
		}
		held := filepath.Join(w.Dir, string("held-"+result.ID))
		if err := syscall.Mkfifo(held, 0o600); err != nil {
			t.Fatal(err)
		}
		gone[name] = make(chan ended, 1)
		go func(done chan<- ended) {
			f, err := os.Open(held)
			if err != nil {
				done <- ended{err: err}
				return
			}
			said, err := io.ReadAll(f)
			_ = f.Close()
			done <- ended{said: said, err: err}
		}(gone[name])
		app.TypeLine(string(result.ID), `exec bash -c '`+traps+`; echo held-$((6*7)); while :; do read line; done' 3>`+held)
		app.AwaitScreen(string(result.ID), "held-42")
	}
	const resistant = "ignores both SIGTERM and SIGHUP"
	closeSession := func(name string) {
		t.Helper()
		closed := closeFromApp(app, sessions[name])
		if !closed.Accepted {
			t.Fatalf("closing the session that %s failed: %s", name, protocol.Deref(closed.Error))
		}
	}
	awaitGone := func(name string) {
		t.Helper()
		select {
		case end := <-gone[name]:
			if end.err != nil {
				t.Errorf("watching the program that %s: %v", name, end.err)
			}
			if clean := name == "exits cleanly on SIGHUP"; clean != (string(end.said) == "cleanly\n") {
				t.Errorf("the program that %s said %q on its way out, want a clean exit only from the one that heeds SIGHUP", name, end.said)
			}
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("the program that %s still runs %s after its pane closed", name, fakeagent.HangGuard)
		}
	}

	closeSession(resistant)
	w.awaitTimer(pty.KillDeadlineTimer)
	select {
	case <-gone[resistant]:
		t.Fatalf("the program that %s ended before its %s close grace", resistant, shellCloseGrace)
	default:
	}
	w.advance(shellCloseGrace)
	awaitGone(resistant)
	for name := range sessions {
		if name != resistant {
			closeSession(name)
			awaitGone(name)
		}
	}
}

const shellCloseGrace = 500 * time.Millisecond
