package bridge_test

import (
	"bufio"
	"bytes"
	"compress/flate"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/stepclock"
)

// envDriver names a program that takes the far side of each bridge in another language: rust/attn-links/examples/bridge_driver.rs.
// scripts/test-go.sh builds it.
const envDriver = "ATTN_LINKS_DRIVER"

const chatLoads = 40

type order struct {
	ID       uint64     `json:"id"`
	Op       string     `json:"op"`
	Bridge   string     `json:"bridge,omitempty"`
	Socket   string     `json:"socket,omitempty"`
	HostKey  string     `json:"host_key,omitempty"`
	Build    string     `json:"build,omitempty"`
	Instance string     `json:"instance,omitempty"`
	Pin      *[2]string `json:"pin,omitempty"`
	Request  any        `json:"request,omitempty"`
	Count    int        `json:"count,omitempty"`
	Bytes    int        `json:"bytes,omitempty"`
	Resume   *int       `json:"resume,omitempty"`
}

type side interface {
	obey(order) (json.RawMessage, error)
	// stop ends the side and reports what it left running.
	stop() error
}

func madeUp(n int) []byte {
	data := make([]byte, n)
	for i := range data {
		data[i] = byte(i*7 + i/251)
	}
	return data
}

func digest(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

func madeUpInfo() ptybackend.AttachInfo {
	return ptybackend.AttachInfo{
		LastSeq: 7, Cols: 80, Rows: 24, PID: 4242, Running: true, ExitSignal: new("SIGHUP"),
		GhosttySnapshot: []byte{0, 255, 10}, GhosttySnapshotFormat: "vt",
		GhosttyBlocks:              []pty.AttachBlockData{{ID: 3, PromptRow: -4, InputRow: new(int32(1)), Command: new("ls <&> \xe2\x80\xa8"), ExitCode: new(int32(2))}},
		GhosttyScrollbackTruncated: true,
	}
}

type courierLife struct{ *goSide }

func (l courierLife) Context() context.Context { return l.ctx }
func (l courierLife) Go(_ string, fn func()) bool {
	l.workers.Go(fn)
	return true
}

// awaited is a bridge that may still come up. It has none when a later one came up first.
type awaited struct {
	came chan struct{}
	conn *bridge.Conn
}

func (a *awaited) settle(conn *bridge.Conn) {
	a.conn = conn
	close(a.came)
}

func (a *awaited) settled() bool {
	select {
	case <-a.came:
		return true
	default:
		return false
	}
}

type goSide struct {
	ctx      context.Context
	cancel   context.CancelFunc
	couriers *courier.Couriers
	workers  sync.WaitGroup
	mu       sync.Mutex
	bridges  map[string]*awaited
}

func newGoSide() *goSide {
	ctx, cancel := context.WithCancel(context.Background())
	s := &goSide{ctx: ctx, cancel: cancel, bridges: map[string]*awaited{}}
	s.couriers = courier.New(courierLife{s}, stepclock.Process())
	return s
}

func (s *goSide) stop() error {
	s.cancel()
	s.workers.Wait()
	return nil
}

func (s *goSide) awaitedLocked(name string) *awaited {
	if s.bridges[name] == nil {
		s.bridges[name] = &awaited{came: make(chan struct{})}
	}
	return s.bridges[name]
}

func (s *goSide) took(name string, conn *bridge.Conn) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.awaitedLocked(name)
	for other, bridge := range s.bridges {
		if other == name {
			bridge.settle(conn)
		} else if !bridge.settled() {
			bridge.settle(nil)
		}
	}
}

func (s *goSide) bridge(name string) (*bridge.Conn, error) {
	s.mu.Lock()
	waiting := s.awaitedLocked(name)
	s.mu.Unlock()
	<-waiting.came
	if waiting.conn == nil {
		return nil, errors.New("no bridge")
	}
	return waiting.conn, nil
}

func (s *goSide) terminal(size int) ptybackend.Stream {
	out := newTerminalOutput()
	s.workers.Go(func() {
		defer close(out.events)
		events := []ptybackend.OutputEvent{
			{Kind: ptybackend.OutputEventKindResize, Cols: 100, Rows: 30, XPixel: 9, YPixel: 18},
			{Kind: ptybackend.OutputEventKindPlacements, Seq: 2, Placements: []pty.KittyPlacement{{ImageID: 5, Z: -1, ImageGeneration: 1<<64 - 1}}},
		}
		seq := uint32(0)
		for chunk := range slices.Chunk(madeUp(size), 48<<10) {
			seq++
			events = append(events, ptybackend.OutputEvent{Kind: ptybackend.OutputEventKindOutput, Data: chunk, Seq: seq})
		}
		for _, event := range append(events, ptybackend.OutputEvent{Kind: ptybackend.OutputEventKindDesync, Reason: "subscriber overflow"}) {
			select {
			case out.events <- event:
			case <-out.done:
				return
			}
		}
	})
	return out
}

func chat() courier.Source {
	n := 0
	return func(ctx context.Context) ([]byte, bool, error) {
		if n == chatLoads {
			<-ctx.Done()
			return nil, false, errors.New("the chat ended")
		}
		n++
		return fmt.Appendf(nil, "load %d %s", n, strings.Repeat("x", 400)), n == 1, nil
	}
}

func (s *goSide) handlers() bridge.Handlers {
	serve := func(serve func(*bridge.Conn, bridge.NewChannel)) func(*bridge.Conn, bridge.NewChannel) {
		return func(conn *bridge.Conn, incoming bridge.NewChannel) {
			s.workers.Go(func() { serve(conn, incoming) })
		}
	}
	return bridge.Handlers{
		"call": serve(func(conn *bridge.Conn, incoming bridge.NewChannel) {
			header := len(bridge.CallHeader(incoming))
			bridge.AnswerContext(conn.Context(), incoming, func(ctx context.Context, raw []byte) (any, error) {
				var request map[string]string
				if err := json.Unmarshal(raw, &request); err != nil {
					return nil, err
				}
				switch request["cmd"] {
				case "fail":
					return nil, errors.New("this call <fails>")
				case "wait":
					<-ctx.Done()
					return nil, nil
				}
				return map[string]any{"header": header, "bytes": len(request["text"]), "cmd": request["cmd"]}, nil
			})
		}),
		bridge.InputChannel: serve(func(_ *bridge.Conn, incoming bridge.NewChannel) {
			bridge.ServeInput(incoming, func(raw json.RawMessage, answer func(error)) {
				var request struct{ N int }
				if err := json.Unmarshal(raw, &request); err != nil {
					answer(err)
				} else if request.N%3 == 2 {
					answer(fmt.Errorf("input %d", request.N))
				} else {
					answer(nil)
				}
			})
		}),
		bridge.AttachChannel: serve(func(conn *bridge.Conn, incoming bridge.NewChannel) {
			_ = conn.ServeAttach(conn.Context(), incoming, func(request bridge.AttachRequest) (ptybackend.AttachInfo, ptybackend.Stream, error) {
				size, err := strconv.Atoi(string(request.Terminal))
				if err != nil {
					return ptybackend.AttachInfo{}, nil, fmt.Errorf("session not found: %s", request.Terminal)
				}
				return madeUpInfo(), s.terminal(size), nil
			})
		}),
		"file": serve(func(conn *bridge.Conn, incoming bridge.NewChannel) {
			channel, requests, err := incoming.Accept()
			if err != nil {
				return
			}
			stream := conn.Bulk(conn.Context(), channel, requests)
			defer stream.Close()
			_, _ = io.Copy(struct{ io.Writer }{stream}, struct{ io.Reader }{stream})
			_ = stream.CloseWrite()
			_, _ = io.Copy(io.Discard, stream)
		}),
		bridge.CourierChannel: serve(func(conn *bridge.Conn, incoming bridge.NewChannel) {
			_ = conn.ServeCourier(conn.Context(), incoming, func(request bridge.CourierRequest, screen courier.Screen) (bridge.CourierHold, error) {
				return s.couriers.Carry(request.Courier, request.Resume, screen, func(context.Context) (courier.Source, error) { return chat(), nil })
			})
		}),
	}
}

func goIdentity(o order, name string) bridge.Identity {
	return bridge.Identity{DaemonID: "go-daemon", Name: name, Instance: o.Instance, Home: "/home/go", Build: bridge.Build{Version: o.Build, SourceFingerprint: "same", ProtocolVersion: "1"}}
}

func (s *goSide) serve(o order) (any, error) {
	listener, err := net.Listen("unix", o.Socket)
	if err != nil {
		return nil, err
	}
	cfg := bridge.ServerConfig{HostKeyPath: o.HostKey, Self: func() bridge.Identity { return goIdentity(o, "go box") }, Handlers: s.handlers()}
	s.workers.Go(func() {
		_ = bridge.Serve(s.ctx, listener, cfg, func(conn *bridge.Conn) { s.took(conn.Peer().Name, conn) })
	})
	return nil, nil
}

func (s *goSide) dial(o order) (any, error) {
	raw, err := net.Dial("unix", o.Socket)
	if err != nil {
		return nil, err
	}
	cfg := bridge.DialConfig{Conn: raw, Self: goIdentity(o, o.Bridge), Handlers: s.handlers()}
	if o.Pin != nil {
		cfg.Pin = &bridge.Pin{HostKey: o.Pin[0], DaemonID: o.Pin[1]}
	}
	conn, seen, err := bridge.Dial(s.ctx, cfg)
	if err != nil {
		return nil, err
	}
	s.took(o.Bridge, conn)
	return map[string]any{"host_key": seen.HostKey, "daemon_id": seen.DaemonID, "fingerprint": seen.Fingerprint(), "peer": conn.Peer()}, nil
}

func (s *goSide) carryOut(o order) (any, error) {
	switch o.Op {
	case "serve":
		return s.serve(o)
	case "dial":
		return s.dial(o)
	}
	conn, err := s.bridge(o.Bridge)
	if err != nil {
		return nil, err
	}
	switch o.Op {
	case "call":
		var response json.RawMessage
		err := conn.Call(conn.Context(), "call", o.Request, &response)
		return response, err
	case "input":
		answers := make(chan string, o.Count)
		for n := range o.Count {
			conn.Send(map[string]int{"n": n}, func(err error) {
				if err != nil {
					answers <- err.Error()
				} else {
					answers <- ""
				}
			})
		}
		said := []string{}
		for range o.Count {
			said = append(said, <-answers)
		}
		return said, nil
	case "attach":
		info, stream, err := conn.Attach(conn.Context(), bridge.AttachRequest{Terminal: harness.TerminalID(o.Request.(string))})
		if err != nil {
			return nil, err
		}
		defer stream.Close()
		var output []byte
		var kinds []string
		for event := range stream.Events() {
			if len(kinds) == 0 || kinds[len(kinds)-1] != string(event.Kind) {
				kinds = append(kinds, string(event.Kind))
			}
			output = append(output, event.Data...)
			ack(stream)
		}
		return map[string]any{"info": reflect.DeepEqual(info, madeUpInfo()), "kinds": kinds, "bytes": len(output), "digest": digest(output)}, nil
	case "file":
		channel, requests, err := conn.Open(conn.Context(), "file", []byte("{}"))
		if err != nil {
			return nil, err
		}
		stream := conn.Bulk(conn.Context(), channel, requests)
		defer stream.Close()
		wrote := make(chan error, 1)
		go func() {
			_, err := stream.Write(madeUp(o.Bytes))
			_ = stream.CloseWrite()
			wrote <- err
		}()
		back, err := io.ReadAll(stream)
		if err := errors.Join(<-wrote, err); err != nil {
			return nil, err
		}
		return map[string]any{"bytes": len(back), "digest": digest(back)}, nil
	case "courier", "courier_close":
		return s.courier(conn, o)
	case "close":
		return nil, conn.Close()
	case "ended":
		return conn.Err().Error(), nil
	}
	return nil, fmt.Errorf("no order %s", o.Op)
}

func (s *goSide) courier(conn *bridge.Conn, o order) (any, error) {
	messages, end := make(chan courier.Message, 4096), make(chan string, 1)
	stream, err := conn.Courier(conn.Context(), bridge.CourierRequest{Session: "chat", Courier: "one", Resume: o.Resume}, courier.Screen{
		Send: func(m courier.Message) { messages <- m },
		End:  func(why string) { end <- "ended: " + why },
		Lost: func(why string) { end <- "lost: " + why },
	})
	if err != nil {
		return nil, err
	}
	taken := carried{}
	take := func(m courier.Message) {
		stream.Ack(m.N)
		taken.Messages = append(taken.Messages, carriedMessage{N: m.N, Fresh: m.Fresh, Deflated: m.Deflated})
	}
	for len(taken.Messages) < o.Count && taken.End == "" {
		select {
		case m := <-messages:
			take(m)
		case taken.End = <-end:
			for len(messages) > 0 && len(taken.Messages) < o.Count {
				take(<-messages)
			}
		}
	}
	if o.Op == "courier_close" {
		stream.Close()
	} else {
		stream.Leave()
	}
	return taken, nil
}

type carriedMessage struct {
	N        int    `json:"n"`
	Fresh    bool   `json:"fresh"`
	Deflated []byte `json:"deflated"`
}

type carried struct {
	Messages []carriedMessage `json:"messages"`
	End      string           `json:"end"`
}

func (s *goSide) obey(o order) (json.RawMessage, error) {
	result, err := s.carryOut(o)
	if err != nil {
		return nil, err
	}
	return json.Marshal(result)
}

// drivenSide is a side in another process, which takes orders on its input and answers on its output.
type drivenSide struct {
	process *exec.Cmd
	input   io.WriteCloser
	stopped chan error

	mu      sync.Mutex
	last    uint64
	waiting map[uint64]chan drivenAnswer
}

type drivenAnswer struct {
	ID     uint64          `json:"id"`
	Result json.RawMessage `json:"result"`
	Error  string          `json:"error"`
	Event  string          `json:"event"`
	Clean  bool            `json:"clean"`
	Left   json.RawMessage `json:"left"`
}

func startDriven(t *testing.T, program string) *drivenSide {
	t.Helper()
	process := exec.Command(program)
	process.Stderr = os.Stderr
	input, err := process.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	output, err := process.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := process.Start(); err != nil {
		t.Fatal(err)
	}
	s := &drivenSide{process: process, input: input, stopped: make(chan error, 1), waiting: map[uint64]chan drivenAnswer{}}
	go s.read(output)
	return s
}

func (s *drivenSide) read(output io.Reader) {
	left := errors.New("the driver ended without a word")
	lines := bufio.NewReader(output)
	for {
		line, err := lines.ReadBytes('\n')
		if err != nil {
			break
		}
		var said drivenAnswer
		if err := json.Unmarshal(line, &said); err != nil {
			left = fmt.Errorf("the driver said %q: %w", line, err)
			break
		}
		switch said.Event {
		case "":
			s.mu.Lock()
			waiting := s.waiting[said.ID]
			delete(s.waiting, said.ID)
			s.mu.Unlock()
			waiting <- said
		case "stopped":
			if left = nil; !said.Clean {
				left = fmt.Errorf("the driver still ran after its stop: %s", said.Left)
			}
		}
	}
	_ = s.process.Wait()
	s.mu.Lock()
	for id, waiting := range s.waiting {
		waiting <- drivenAnswer{ID: id, Error: "the driver is gone"}
	}
	s.waiting = nil
	s.mu.Unlock()
	s.stopped <- left
}

func (s *drivenSide) obey(o order) (json.RawMessage, error) {
	answered := make(chan drivenAnswer, 1)
	s.mu.Lock()
	if s.waiting == nil {
		s.mu.Unlock()
		return nil, errors.New("the driver is gone")
	}
	s.last++
	o.ID = s.last
	s.waiting[o.ID] = answered
	line, err := json.Marshal(o)
	if err == nil {
		_, err = s.input.Write(append(line, '\n'))
	}
	s.mu.Unlock()
	if err != nil {
		return nil, err
	}
	answer := <-answered
	if answer.Error != "" {
		return nil, errors.New(answer.Error)
	}
	return answer.Result, nil
}

func (s *drivenSide) stop() error {
	_ = s.input.Close()
	return <-s.stopped
}

func farSide(t *testing.T) side {
	t.Helper()
	program := os.Getenv(envDriver)
	if program == "" {
		t.Fatalf("%s names no program for the far side: run this test with scripts/test-go.sh, which builds one", envDriver)
	}
	return startDriven(t, program)
}

// cable joins two sockets. It can be cut for good once it has carried a number of bytes one way.
type cable struct {
	mu      sync.Mutex
	answers bool
	after   int
	joined  []net.Conn
}

func layCable(t *testing.T, at, to string) *cable {
	t.Helper()
	listener, err := net.Listen("unix", at)
	if err != nil {
		t.Fatal(err)
	}
	c := &cable{after: -1}
	go func() {
		for {
			from, err := listener.Accept()
			if err != nil {
				return
			}
			far, err := net.Dial("unix", to)
			if err != nil {
				_ = from.Close()
				continue
			}
			c.join(from, far)
		}
	}()
	t.Cleanup(func() {
		_ = listener.Close()
		c.mu.Lock()
		defer c.mu.Unlock()
		for _, conn := range c.joined {
			_ = conn.Close()
		}
	})
	return c
}

func (c *cable) join(from, far net.Conn) {
	c.mu.Lock()
	answers, after := c.answers, c.after
	c.after = -1
	c.joined = append(c.joined, from, far)
	c.mu.Unlock()
	carry := func(to, from net.Conn, limited bool) {
		if limited && after >= 0 {
			_, _ = io.CopyN(to, from, int64(after))
		} else {
			_, _ = io.Copy(to, from)
		}
		_ = from.Close()
		_ = to.Close()
	}
	go carry(far, from, !answers)
	go carry(from, far, answers)
}

// cutNext cuts the next connection after that many bytes of the dialing side, or of the answering side.
func (c *cable) cutNext(answers bool, after int) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.answers, c.after = answers, after
}

type linkedSides struct {
	t             *testing.T
	home, outpost side
	cable         *cable
	dialed        string
	homeBuild     string
	dials         int
}

func linkSides(t *testing.T, home, outpost side) *linkedSides {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "br")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	listens := filepath.Join(dir, "s")
	l := &linkedSides{t: t, home: home, outpost: outpost, dialed: filepath.Join(dir, "c"), homeBuild: "1"}
	if _, err := outpost.obey(order{Op: "serve", Socket: listens, HostKey: filepath.Join(dir, "k"), Build: "1", Instance: "default"}); err != nil {
		t.Fatal(err)
	}
	l.cable = layCable(t, l.dialed, listens)
	return l
}

type seenPeer struct {
	HostKey     string          `json:"host_key"`
	DaemonID    string          `json:"daemon_id"`
	Fingerprint string          `json:"fingerprint"`
	Peer        bridge.Identity `json:"peer"`
	bridge      string
}

func (l *linkedSides) dial(pin *[2]string) (seenPeer, error) {
	l.dials++
	seen := seenPeer{bridge: fmt.Sprintf("home %d", l.dials)}
	raw, err := l.home.obey(order{Op: "dial", Bridge: seen.bridge, Socket: l.dialed, Build: l.homeBuild, Instance: "default", Pin: pin})
	if err == nil {
		err = json.Unmarshal(raw, &seen)
	}
	return seen, err
}

func (l *linkedSides) hangUp(bridge string) {
	l.t.Helper()
	if _, err := l.home.obey(order{Op: "close", Bridge: bridge}); err != nil {
		l.t.Error(err)
	}
	for _, s := range []side{l.home, l.outpost} {
		if _, err := s.obey(order{Op: "ended", Bridge: bridge}); err != nil {
			l.t.Error(err)
		}
	}
}

func eachWay(t *testing.T, test func(t *testing.T, home, outpost side)) {
	for _, name := range []string{"Go home", "Go outpost"} {
		t.Run(name, func(t *testing.T) {
			near, far := side(newGoSide()), farSide(t)
			t.Cleanup(func() {
				if err := errors.Join(near.stop(), far.stop()); err != nil {
					t.Error(err)
				}
			})
			if name == "Go home" {
				test(t, near, far)
			} else {
				test(t, far, near)
			}
		})
	}
}

func inflated(t *testing.T, messages []carriedMessage) string {
	t.Helper()
	var all []byte
	for _, m := range messages {
		all = append(all, m.Deflated...)
	}
	text, err := io.ReadAll(flate.NewReader(bytes.NewReader(append(all, 1, 0, 0, 0xff, 0xff))))
	if err != nil {
		t.Errorf("the chat does not inflate: %v", err)
	}
	return string(text)
}

func wholeChat() string {
	var text strings.Builder
	for n := range chatLoads {
		fmt.Fprintf(&text, "load %d %s", n+1, strings.Repeat("x", 400))
	}
	return text.String()
}

type copied struct {
	Info   bool     `json:"info"`
	Kinds  []string `json:"kinds"`
	Bytes  int      `json:"bytes"`
	Digest string   `json:"digest"`
}

// carriesEverything asks one side for all that a bridge carries, and reports what does not arrive whole.
func carriesEverything(t *testing.T, s side, name, bridgeName string) {
	var work sync.WaitGroup
	defer work.Wait()
	asks := func(o order, into any) error {
		o.Bridge = bridgeName
		raw, err := s.obey(o)
		if err == nil {
			err = json.Unmarshal(raw, into)
		}
		return err
	}
	for _, size := range []int{0, 100, 256 << 10, 3 << 20} {
		work.Go(func() {
			var got struct {
				Header, Bytes int
				Cmd           string
			}
			err := asks(order{Op: "call", Request: map[string]string{"cmd": "echo", "text": strings.Repeat("a", size)}}, &got)
			if err != nil || got.Bytes != size || got.Cmd != "echo" {
				t.Errorf("%s: a call of %d bytes answered %+v, %v", name, size, got, err)
			}
			if large := size >= 256<<10; large == (got.Header > size) {
				t.Errorf("%s: a call of %d bytes showed a header of %d", name, size, got.Header)
			}
		})
	}
	work.Go(func() {
		if err := asks(order{Op: "call", Request: map[string]string{"cmd": "fail"}}, nil); err == nil || err.Error() != "this call <fails>" {
			t.Errorf("%s: a failing call answered %v", name, err)
		}
	})
	work.Go(func() {
		var got []string
		err := asks(order{Op: "input", Count: 300}, &got)
		for n := range got {
			want := ""
			if n%3 == 2 {
				want = fmt.Sprintf("input %d", n)
			}
			if got[n] != want {
				t.Errorf("%s: input %d answered %q", name, n, got[n])
			}
		}
		if err != nil || len(got) != 300 {
			t.Errorf("%s: %d inputs answered, %v", name, len(got), err)
		}
	})
	work.Go(func() {
		if err := asks(order{Op: "attach", Request: "gone"}, nil); err == nil || !strings.Contains(err.Error(), "session not found: gone") {
			t.Errorf("%s: attach to no terminal: %v", name, err)
		}
	})
	work.Go(func() {
		const size = 3 << 20
		var got copied
		err := asks(order{Op: "attach", Request: strconv.Itoa(size)}, &got)
		if want := (copied{Info: true, Kinds: []string{"resize", "kitty_placements", "output", "desync"}, Bytes: size, Digest: digest(madeUp(size))}); err != nil || !reflect.DeepEqual(got, want) {
			t.Errorf("%s: a terminal arrived as %+v, %v", name, got, err)
		}
	})
	work.Go(func() {
		const size = 5 << 20
		var got copied
		err := asks(order{Op: "file", Bytes: size}, &got)
		if want := (copied{Bytes: size, Digest: digest(madeUp(size))}); err != nil || !reflect.DeepEqual(got, want) {
			t.Errorf("%s: a file came back as %+v, %v", name, got, err)
		}
	})
	work.Go(func() {
		var first, rest carried
		if err := asks(order{Op: "courier", Count: 10}, &first); err != nil || len(first.Messages) != 10 {
			t.Errorf("%s: the chat's start: %d messages, end %q, %v", name, len(first.Messages), first.End, err)
			return
		}
		if err := asks(order{Op: "courier_close", Count: chatLoads - 10, Resume: new(10)}, &rest); err != nil {
			t.Errorf("%s: the chat's rest: %v", name, err)
			return
		}
		if text := inflated(t, append(first.Messages, rest.Messages...)); text != wholeChat() {
			t.Errorf("%s: the chat of %d and %d messages arrived as %d bytes", name, len(first.Messages), len(rest.Messages), len(text))
		}
	})
}

func TestABridgeCarriesEverythingBothWays(t *testing.T) {
	eachWay(t, func(t *testing.T, home, outpost side) {
		l := linkSides(t, home, outpost)
		seen, err := l.dial(nil)
		if err != nil {
			t.Fatal(err)
		}
		if seen.Fingerprint != (bridge.Pin{HostKey: seen.HostKey}).Fingerprint() || seen.Fingerprint == "" || seen.Peer.DaemonID != seen.DaemonID {
			t.Errorf("the home saw %+v", seen)
		}
		var both sync.WaitGroup
		both.Go(func() { carriesEverything(t, home, "home", seen.bridge) })
		both.Go(func() { carriesEverything(t, outpost, "outpost", seen.bridge) })
		both.Wait()
		l.hangUp(seen.bridge)
		if _, err := l.dial(&[2]string{seen.HostKey, seen.DaemonID}); err != nil {
			t.Errorf("a pinned outpost: %v", err)
		}
	})
}

func TestABridgeRefusesAPeerThatDoesNotFit(t *testing.T) {
	eachWay(t, func(t *testing.T, home, outpost side) {
		l := linkSides(t, home, outpost)
		seen, err := l.dial(nil)
		if err != nil {
			t.Fatal(err)
		}
		refused := func(pin *[2]string, want string) {
			t.Helper()
			if _, err := l.dial(pin); err == nil || !strings.Contains(err.Error(), want) {
				t.Errorf("dialed with pin %v: %v, want %q", pin, err, want)
			}
		}
		refused(&[2]string{publicKey(t, testKey(t)), seen.DaemonID}, "changed host key")
		refused(&[2]string{seen.HostKey, "another"}, "changed daemon id: pinned another, received "+seen.DaemonID)
		l.homeBuild = "2"
		refused(nil, "build")
	})
}

func TestABridgeCutAnywhereEndsBothSidesAndTheNextCarriesOn(t *testing.T) {
	eachWay(t, func(t *testing.T, home, outpost side) {
		l := linkSides(t, home, outpost)
		for _, answers := range []bool{false, true} {
			for _, after := range []int{0, 1, 5, 300, 1200, 1500, 1800, 2500, 3500, 5000, 5600, 6200, 7000, 9000, 15000, 40000, 120000, 400000, 1 << 20, 3 << 20} {
				l.cable.cutNext(answers, after)
				l.workThroughACut(fmt.Sprintf("answers=%v after=%d", answers, after))
			}
		}
	})
}

func (l *linkedSides) workThroughACut(name string) {
	t := l.t
	sides := [2]side{l.home, l.outpost}
	var before [2]carried
	var work sync.WaitGroup
	if cut, err := l.dial(nil); err == nil {
		for i, s := range sides {
			for _, o := range []order{
				{Op: "call", Request: map[string]string{"cmd": "wait"}},
				{Op: "call", Request: map[string]string{"cmd": "echo", "text": strings.Repeat("a", 1<<20)}},
				{Op: "input", Count: 300},
				{Op: "attach", Request: strconv.Itoa(20 << 20)},
				{Op: "file", Bytes: 20 << 20},
				{Op: "ended"},
			} {
				o.Bridge = cut.bridge
				work.Go(func() { _, _ = s.obey(o) })
			}
			work.Go(func() {
				if raw, err := s.obey(order{Op: "courier", Bridge: cut.bridge, Count: chatLoads}); err == nil {
					_ = json.Unmarshal(raw, &before[i])
				}
			})
		}
		_, _ = l.home.obey(order{Op: "ended", Bridge: cut.bridge})
	}
	next, err := l.dial(nil)
	if err != nil {
		t.Fatalf("%s: dial again: %v", name, err)
	}
	if _, err := l.outpost.obey(order{Op: "call", Bridge: next.bridge, Request: map[string]string{"cmd": "echo"}}); err != nil {
		t.Errorf("%s: the outpost calls again: %v", name, err)
	}
	work.Wait()
	for i, s := range sides {
		resume := order{Op: "courier_close", Bridge: next.bridge, Count: chatLoads - len(before[i].Messages)}
		if n := len(before[i].Messages); n > 0 {
			resume.Resume = new(before[i].Messages[n-1].N)
		}
		var after carried
		raw, err := s.obey(resume)
		if err == nil {
			err = json.Unmarshal(raw, &after)
		}
		if err != nil {
			t.Errorf("%s: side %d carries its chat on: %v", name, i, err)
		}
		if text := inflated(t, append(before[i].Messages, after.Messages...)); text != wholeChat() {
			t.Errorf("%s: side %d has %d and %d messages of its chat, %d bytes", name, i, len(before[i].Messages), len(after.Messages), len(text))
		}
		if _, err := s.obey(order{Op: "attach", Bridge: next.bridge, Request: "100000"}); err != nil {
			t.Errorf("%s: side %d attaches again: %v", name, i, err)
		}
	}
	l.hangUp(next.bridge)
}

func TestATransferItsReaderAbandonsGivesTheBridgeItsCreditBack(t *testing.T) {
	eachWay(t, func(t *testing.T, home, outpost side) {
		l := linkSides(t, home, outpost)
		seen, err := l.dial(nil)
		if err != nil {
			t.Fatal(err)
		}
		near, isHome := home.(*goSide)
		if !isHome {
			near = outpost.(*goSide)
		}
		conn, err := near.bridge(seen.bridge)
		if err != nil {
			t.Fatal(err)
		}
		for range 3 {
			channel, requests, err := conn.Open(conn.Context(), "file", []byte("{}"))
			if err != nil {
				t.Fatal(err)
			}
			stream := conn.Bulk(conn.Context(), channel, requests)
			if _, err := stream.Write(make([]byte, bridge.BulkCredit+(64<<10))); err != nil {
				t.Fatal(err)
			}
			if _, err := io.ReadFull(channel, make([]byte, bridge.BulkCredit)); err != nil {
				t.Fatal(err)
			}
			_ = stream.Close()
		}
		carriesEverything(t, near, "after the abandoned transfers", seen.bridge)
		l.hangUp(seen.bridge)
	})
}
