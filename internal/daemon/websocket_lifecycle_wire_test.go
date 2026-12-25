package daemon_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func transportDial(t *testing.T, ctx context.Context, w *world) *websocket.Conn {
	t.Helper()
	transport := &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) { return w.Dial(ctx) },
	}
	conn, _, err := websocket.Dial(ctx, "ws://"+w.WSAddr+"/ws", &websocket.DialOptions{
		HTTPClient: &http.Client{Transport: transport},
	})
	if err != nil {
		t.Fatalf("dial the daemon's WebSocket: %v", err)
	}
	conn.SetReadLimit(-1)
	t.Cleanup(func() { _ = conn.CloseNow() })
	return conn
}

func transportHello(clientID string, capabilities ...string) protocol.ClientHelloMessage {
	hello := protocol.ClientHelloMessage{
		Cmd:          protocol.CmdClientHello,
		ClientKind:   protocol.ClientKindNativeApp,
		Version:      "protocol-" + protocol.ProtocolVersion,
		Capabilities: append([]string{}, capabilities...),
		ClientToken:  protocol.Ptr(config.ClientToken()),
	}
	if clientID != "" {
		hello.ClientID = protocol.Ptr(clientID)
	}
	return hello
}

func transportPeer(w *world, capabilities ...string) *testworld.Peer {
	w.T.Helper()
	p := w.Connect(transportHello("", capabilities...), nil)
	p.Initial = testworld.Await[protocol.InitialStateMessage](p, protocol.EventInitialState, nil)
	return p
}

type transportFrame struct {
	binary bool
	data   []byte
	event  string
}

type transportRawPeer struct {
	t      *testing.T
	conn   *websocket.Conn
	frames chan transportFrame
}

func transportConnectRaw(t *testing.T, w *world, capabilities ...string) *transportRawPeer {
	t.Helper()
	p := transportStart(t, w, capabilities...)
	p.next("initial_state", func(f transportFrame) bool { return f.event == protocol.EventInitialState })
	return p
}

// transportStart says hello and does not wait for the first screen.
func transportStart(t *testing.T, w *world, capabilities ...string) *transportRawPeer {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	p := &transportRawPeer{t: t, conn: transportDial(t, ctx, w), frames: make(chan transportFrame, 4096)}
	go func() {
		defer close(p.frames)
		for {
			kind, data, err := p.conn.Read(context.Background())
			if err != nil {
				return
			}
			frame := transportFrame{binary: kind == websocket.MessageBinary, data: data}
			if !frame.binary {
				var envelope struct {
					Event string `json:"event"`
				}
				_ = json.Unmarshal(data, &envelope)
				frame.event = envelope.Event
			}
			p.frames <- frame
		}
	}()
	p.send(transportHello("", capabilities...))
	return p
}

func (p *transportRawPeer) send(cmd any) {
	p.t.Helper()
	payload, err := json.Marshal(cmd)
	if err != nil {
		p.t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if err := p.conn.Write(ctx, websocket.MessageText, payload); err != nil {
		p.t.Fatalf("send %s: %v", payload, err)
	}
}

func (p *transportRawPeer) next(awaiting string, match func(transportFrame) bool) transportFrame {
	p.t.Helper()
	deadline := time.After(fakeagent.HangGuard)
	for {
		select {
		case frame, open := <-p.frames:
			if !open {
				p.t.Fatalf("the connection closed while awaiting %s", awaiting)
			}
			if match(frame) {
				return frame
			}
		case <-deadline:
			p.t.Fatalf("still awaiting %s after %s", awaiting, fakeagent.HangGuard)
		}
	}
}

func TestWhatAnAppSentRightBeforeItClosedIsCarriedOut(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	registerSessions(t, w, cli, "asker")
	asked, err := cli.AskOpen("asker", "", cacheAsk, "Cache store", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	built := w.PauseAt(pausepoint.DaemonInitialStateBuilt)
	leaving := transportStart(t, w)
	built.Await()
	leaving.send(protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "last-words", AskID: asked.ID,
		Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
	})
	if err := leaving.conn.Close(websocket.StatusNormalClosure, ""); err != nil {
		t.Fatalf("close after the answer: %v", err)
	}
	built.Release()
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		return len(m.Asks) == 1 && m.Asks[0].Reply != nil
	})
}

func TestEditsSentRightBeforeAnEditorClosedAreKept(t *testing.T) {
	w := newWorld(t)
	path := writeNotes(t, w)
	leaving, staying := liveOpen(t, w.TrustedApp(), path), liveOpen(t, w.TrustedApp(), path)
	before := leaving.confirmed.Text
	// 50 were carried out before the close arrived; of 500, some were lost in 5 of 5 runs of a daemon that skipped them (2026-12-25).
	const edits = 500
	for i := range edits {
		leaving.send(fmt.Sprintf("edit-%d", i), insertAt(0, "x"))
		leaving.rev++
	}
	leaving.p.Close()
	staying.followTo(leaving.rev)
	if want := strings.Repeat("x", edits) + before; staying.confirmed.Text != want {
		t.Fatalf("after its last editor closed the document reads %q, want %q", staying.confirmed.Text, want)
	}
}
