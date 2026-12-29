package testworld

import (
	"bufio"
	"fmt"
	"net"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/faultpoint"
)

// faults is a stack's end of the fault socket its daemon dials at start. A restarted daemon starts with no fault in
// force.
type faults struct {
	t        testing.TB
	socket   string
	accepted chan net.Conn
	mu       sync.Mutex
	conn     net.Conn
	replies  *bufio.Reader
}

func listenForFaults(t testing.TB, dir string) *faults {
	t.Helper()
	f := &faults{t: t, socket: filepath.Join(dir, "fault.sock"), accepted: make(chan net.Conn, 16)}
	listener, err := net.Listen("unix", f.socket)
	if err != nil {
		t.Fatalf("listen for faults: %v", err)
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			f.accepted <- conn
		}
	}()
	t.Cleanup(func() {
		_ = listener.Close()
		go func() {
			<-done
			close(f.accepted)
		}()
		for conn := range f.accepted {
			conn.Close()
		}
		if f.conn != nil {
			f.conn.Close()
		}
	})
	return f
}

func (f *faults) take(conn net.Conn) {
	if f.conn != nil {
		f.conn.Close()
	}
	f.conn, f.replies = conn, bufio.NewReader(conn)
}

func (f *faults) env() string { return faultpoint.EnvSocket + "=" + f.socket }

func (f *faults) refuse(name string) (lift func()) {
	f.t.Helper()
	f.send("set " + name)
	return func() {
		f.t.Helper()
		f.send("clear " + name)
	}
}

func (f *faults) send(request string) {
	f.t.Helper()
	f.mu.Lock()
	defer f.mu.Unlock()
	clearing := strings.HasPrefix(request, "clear ")
	for {
		if !f.connect(!clearing) {
			return
		}
		_ = f.conn.SetDeadline(time.Now().Add(fakeagent.HangGuard))
		reply, err := "", error(nil)
		if _, err = fmt.Fprintln(f.conn, request); err == nil {
			reply, err = f.replies.ReadString('\n')
		}
		if err == nil {
			if reply = strings.TrimSpace(reply); reply != request {
				f.t.Fatalf("the daemon answered %q to %q", reply, request)
			}
			return
		}
		f.conn.Close()
		f.conn = nil
	}
}

// connect takes the newest daemon's connection. With none yet, it waits for one when wait is set; a fault being
// lifted needs none, because a daemon that is gone took its faults with it.
func (f *faults) connect(wait bool) bool {
	f.t.Helper()
	for drained := false; !drained; {
		select {
		case conn := <-f.accepted:
			f.take(conn)
		default:
			drained = true
		}
	}
	if f.conn != nil || !wait {
		return f.conn != nil
	}
	select {
	case conn := <-f.accepted:
		f.take(conn)
		return true
	case <-time.After(fakeagent.HangGuard):
		f.t.Fatalf("no daemon dialed %s within %s", f.socket, fakeagent.HangGuard)
		return false
	}
}

// Refuse puts the fault name, one of faultpoint's, in force in the running daemon and returns the step that lifts it.
func (s *Stack) Refuse(name string) (lift func()) {
	s.T.Helper()
	return s.faults.refuse(name)
}
