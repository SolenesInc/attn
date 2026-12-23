package daemon_test

import (
	"bufio"
	"context"
	"io"
	"net/http"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestADetachSentWhileItsShellIsRevivedTakesEffectAfterTheAttach(t *testing.T) {
	terminalsEndWithDaemon(t)
	w := newWorld(t)
	shell := w.Spawn(w.App(), shellHarness, w.Path("shop"))
	w.stop()
	opening := w.PauseAt(pausepoint.AttachRevivePending)
	w.start()
	leaving, staying := w.App(), w.App()
	terminal := protocol.TerminalID(leaving.Terminal(shell))
	leaving.Send(protocol.AttachSessionMessage{Cmd: protocol.CmdAttachSession, ID: terminal,
		AttachPolicy: protocol.Ptr(protocol.AttachPolicyRevive), Cols: protocol.Ptr(100), Rows: protocol.Ptr(30)})
	opening.Await()
	leaving.Send(protocol.DetachSessionMessage{Cmd: protocol.CmdDetachSession, ID: terminal})
	leaving.Sync()
	opening.Release()
	opened := testworld.Await(leaving, protocol.EventAttachResult, func(r protocol.AttachResultMessage) bool { return r.ID == terminal })
	if !opened.Success {
		t.Fatalf("reviving the shell answered %q", protocol.Deref(opened.Error))
	}

	staying.TypeLine(shell, "echo later-$((40+2))")
	staying.AwaitScreen(shell, "later-42")
	leaving.Sync()
	if screen := string(leaving.Screen(shell)); strings.Contains(screen, "later-42") {
		t.Fatalf("an app that detached while the shell was revived still received its output: %q", screen)
	}
}

func TestAPongNobodyAskedForDoesNotAnswerTheNextPing(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_PING_INTERVAL", "100ms")
	t.Setenv("ATTN_HARNESS_WS_PING_TIMEOUT", "500ms")
	w := newWorld(t)
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	conn, err := w.Dial(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	deadline, _ := ctx.Deadline()
	if err := conn.SetDeadline(deadline); err != nil {
		t.Fatal(err)
	}
	if _, err := io.WriteString(conn, "GET /ws HTTP/1.1\r\nHost: "+w.WSAddr+"\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"); err != nil {
		t.Fatal(err)
	}
	reader := bufio.NewReader(conn)
	upgraded, err := http.ReadResponse(reader, nil)
	if err != nil || upgraded.StatusCode != http.StatusSwitchingProtocols {
		t.Fatalf("upgrade the connection: %v %v", upgraded, err)
	}
	unasked := []byte{0x8a, 0x80, 0, 0, 0, 0}
	if _, err := conn.Write(unasked); err != nil {
		t.Fatal(err)
	}

	const opcode, closing, ping = 0x0f, 0x08, 0x09
	pings := 0
	for {
		var header [2]byte
		if _, err := io.ReadFull(reader, header[:]); err != nil {
			if ctx.Err() != nil {
				t.Fatalf("the daemon still holds the connection of a client that answers no ping, %d pings later", pings)
			}
			break
		}
		if header[0]&opcode == closing {
			break
		}
		if header[0]&opcode != ping || header[1] > 125 {
			t.Fatalf("read frame %x from the daemon, want only pings before client_hello", header)
		}
		pings++
		if _, err := io.CopyN(io.Discard, reader, int64(header[1])); err != nil {
			t.Fatal(err)
		}
	}
	if pings != 1 {
		t.Fatalf("the daemon sent %d pings before it dropped a client that answered none, want 1", pings)
	}
}
