package daemon_test

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"testing"

	"nhooyr.io/websocket"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestGardenUpdatesKeepFlowingWhileAClientThatFellBehindIsDropped(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_WRITE_TIMEOUT", "1h")
	t.Setenv("ATTN_HARNESS_WS_PING_INTERVAL", "1h")
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		seed := plantSeedAs(t, cli, "", "Garden delivery under backpressure")
		stalled := evictionStalledClient(t, w, "garden-fell-behind")
		var finalBody string
		for i := range 2*evictionFramesInFlight + 300 {
			finalBody = strconv.Itoa(i)
			if i < 2*evictionFramesInFlight {
				finalBody += evictionFrame
			}
			if _, err := editSeedBody(t, cli, seed, finalBody); err != nil {
				t.Fatalf("edit the seed while another client is stalled: %v", err)
			}
			w.settle()
		}
		testworld.Await(app, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
			return len(m.Seeds) == 1 && m.Seeds[0].ID == seed && m.Seeds[0].Body == finalBody
		})
		evictionAwaitDropped(t, stalled)
		fresh := w.App()
		if string(protocol.Deref(fresh.Initial.SelectedProfileID)) != app.SelectedProfile() {
			t.Fatal("a fresh client could not join the same profile after eviction")
		}
	})
}

func TestAClientWhoseSocketStopsAcceptingWritesIsDropped(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_WRITE_TIMEOUT", "200ms")
	t.Setenv("ATTN_HARNESS_WS_PING_INTERVAL", "1h")
	inWorld(t, func(t *testing.T, w *world) {
		cli := w.Client()
		seed := plantSeedAs(t, cli, "", "Written to a client that stopped reading")
		stalled := evictionStalledClient(t, w, "stopped-reading")
		for i := range 2 * evictionFramesInFlight {
			if _, err := editSeedBody(t, cli, seed, strconv.Itoa(i)+evictionFrame); err != nil {
				t.Fatalf("edit the seed while another client is stalled: %v", err)
			}
		}
		evictionAwaitDropped(t, stalled)
	})
}

func TestAClientThatSendsReadsAndStopsReadingTheAnswersIsDropped(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_WRITE_TIMEOUT", "200ms")
	t.Setenv("ATTN_HARNESS_WS_PING_INTERVAL", "1h")
	inWorld(t, func(t *testing.T, w *world) {
		cli := w.Client()
		seed := plantSeedAs(t, cli, "", "Read and walk away")
		if _, err := editSeedBody(t, cli, seed, evictionFrame); err != nil {
			t.Fatal(err)
		}
		stalled := evictionStalledClient(t, w, "stopped-reading-answers")
		read, err := json.Marshal(protocol.SeedDocumentGetMessage{Cmd: protocol.CmdSeedDocumentGet, SeedID: seed, RequestID: "unread"})
		if err != nil {
			t.Fatal(err)
		}
		evictionAwaitRefused(t, stalled, read)
	})
}

func TestAClientThatStopsAnsweringPingsIsDropped(t *testing.T) {
	t.Setenv("ATTN_HARNESS_WS_PING_INTERVAL", "100ms")
	t.Setenv("ATTN_HARNESS_WS_PING_TIMEOUT", "500ms")
	inWorld(t, func(t *testing.T, w *world) {
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		defer cancel()
		link := &evictionLink{frozen: make(chan struct{}), severed: make(chan struct{}), closed: make(chan struct{})}
		quiet := evictionDialThrough(t, ctx, w, link)
		quiet.SetReadLimit(-1)
		go func() {
			for {
				if _, _, err := quiet.Read(context.Background()); err != nil {
					return
				}
			}
		}()
		evictionHello(t, ctx, quiet, "went-quiet")
		w.settle()
		close(link.frozen)

		select {
		case <-link.severed:
		case <-ctx.Done():
			t.Error("the daemon still holds the connection of a client that stopped answering pings")
		}
	})
}

type evictionLink struct {
	net.Conn
	frozen, severed, closed chan struct{}
	severOnce, closeOnce    sync.Once
}

func (l *evictionLink) Read(p []byte) (int, error) {
	n, err := l.Conn.Read(p)
	select {
	case <-l.frozen:
	default:
		return n, err
	}
	for err == nil {
		_, err = l.Conn.Read(p)
	}
	l.severOnce.Do(func() { close(l.severed) })
	<-l.closed
	return 0, net.ErrClosed
}

func (l *evictionLink) Close() error {
	l.closeOnce.Do(func() { close(l.closed) })
	return l.Conn.Close()
}

func evictionDialThrough(t *testing.T, ctx context.Context, w *world, link *evictionLink) *websocket.Conn {
	t.Helper()
	transport := &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			conn, err := w.Dial(ctx)
			link.Conn = conn
			return link, err
		},
	}
	conn, _, err := websocket.Dial(ctx, "ws://"+w.WSAddr+"/ws", &websocket.DialOptions{
		HTTPClient: &http.Client{Transport: transport},
	})
	if err != nil {
		t.Fatalf("dial the daemon's WebSocket: %v", err)
	}
	t.Cleanup(func() { _ = conn.CloseNow() })
	return conn
}

// A connection whose client reads nothing took 4 MiB before it blocked: the limit in Linux's tcp_wmem.
const evictionFramesInFlight = 32

var evictionFrame = strings.Repeat("x", 4<<20/evictionFramesInFlight)

func evictionStalledClient(t *testing.T, w *world, clientID string) *websocket.Conn {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	conn := transportDial(t, ctx, w)
	conn.SetReadLimit(-1)
	evictionHello(t, ctx, conn, clientID)
	w.settle()
	return conn
}

// evictionAwaitDropped sends reads on conn, without reading, until the daemon refuses them because it closed conn. A
// daemon that still holds conn stops taking them once their answers are stuck.
func evictionAwaitDropped(t *testing.T, conn *websocket.Conn) {
	t.Helper()
	ask, err := json.Marshal(protocol.BusStatusGetMessage{Cmd: protocol.CmdBusStatusGet, RequestID: "unread"})
	if err != nil {
		t.Fatal(err)
	}
	evictionAwaitRefused(t, conn, ask)
}

func evictionAwaitRefused(t *testing.T, conn *websocket.Conn, ask []byte) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	for conn.Write(ctx, websocket.MessageText, ask) == nil {
	}
	if ctx.Err() != nil {
		t.Fatalf("the daemon still holds the connection of a client that stopped reading %s later", fakeagent.HangGuard)
	}
}

func evictionHello(t *testing.T, ctx context.Context, conn *websocket.Conn, clientID string) {
	t.Helper()
	hello, err := json.Marshal(transportHello(clientID))
	if err != nil {
		t.Fatal(err)
	}
	if err := conn.Write(ctx, websocket.MessageText, hello); err != nil {
		t.Fatalf("send client_hello as %s: %v", clientID, err)
	}
}
