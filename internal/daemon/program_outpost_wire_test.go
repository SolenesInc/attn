package daemon_test

import (
	"bufio"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/testworld"
)

// echoProgram is a module's program that answers each line and says goodbye once its stdin closes. Its control folder
// steers it: a fifo named gate holds the goodbye until it is opened, and a file named stubborn makes it outlive its
// stdin with a child beside it. It notes in the log there when it starts and when it says goodbye.
const echoProgram = `#!/bin/sh
ctl=%q
echo $$ >> "$ctl/pids"
echo "start" >> "$ctl/log"
echo "words: $(cat words.txt), kept: $(ls -A "$ATTN_MODULE_FILES" | wc -l | tr -d ' ')"
echo "a first complaint" >&2
while IFS= read -r line; do
  [ "$line" = exit ] && exit 3
  [ "$line" = complain ] && echo "another complaint" >&2
  echo "heard $line"
done
echo "closing"
if [ -f "$ctl/stubborn" ]; then
  sleep 86400 &
  echo $! >> "$ctl/pids"
  echo "staying"
  wait
fi
[ -p "$ctl/gate" ] && cat "$ctl/gate" >/dev/null
echo "goodbye" >> "$ctl/log"
echo "goodbye"
echo "a last complaint" >&2
`

type programFile struct {
	Path string `json:"path"`
	Hash string `json:"hash"`
	Mode uint32 `json:"mode"`
}

// fromOutpost is any message that an outpost sends on a program's channel.
type fromOutpost struct {
	Type   string   `json:"type"`
	Hashes []string `json:"hashes"`
	PID    int      `json:"pid"`
	Reason string   `json:"reason"`
	N      int      `json:"n"`
	Got    int      `json:"got"`
	Line   string   `json:"line"`
	From   int      `json:"from"`
	To     int      `json:"to"`
	Text   string   `json:"text"`
	Exit   struct {
		Code   *int   `json:"code"`
		Signal string `json:"signal"`
	} `json:"exit"`
}

// programHome is a home that the test plays for the world's daemon, which its bridge makes an outpost.
type programHome struct {
	w      *world
	ctl    string
	files  map[string]string
	conn   *bridge.Conn
	starts int
}

func newProgramHome(t *testing.T, w *world) *programHome {
	t.Helper()
	ctl := w.Path("program-control")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	h := &programHome{w: w, ctl: ctl, files: map[string]string{"bin/echo": fmt.Sprintf(echoProgram, ctl), "words.txt": "from home"}}
	h.dial()
	return h
}

func (h *programHome) dial() {
	h.w.T.Helper()
	raw, err := net.Dial("unix", filepath.Join(h.w.Dir, "bridge.sock"))
	if err != nil {
		h.w.T.Fatal(err)
	}
	h.conn, _, err = bridge.Dial(context.Background(), bridge.DialConfig{Conn: raw, Self: bridge.Identity{
		Instance: "default", DaemonID: "d-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", HomeID: "h-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Build: testworld.AttnBuild(h.w.T),
	}})
	if err != nil {
		h.w.T.Fatal(err)
	}
	conn := h.conn
	h.w.T.Cleanup(func() { _ = conn.Close() })
}

func (h *programHome) control(name string) {
	h.w.T.Helper()
	if err := os.WriteFile(filepath.Join(h.ctl, name), nil, 0o644); err != nil {
		h.w.T.Fatal(err)
	}
}

func (h *programHome) log() string {
	content, _ := os.ReadFile(filepath.Join(h.ctl, "log"))
	return strings.Join(strings.Fields(string(content)), " ")
}

// leftOver lists what the outpost holds of the programs it ran for its home, apart from the files that the home sent.
func (h *programHome) leftOver() []string {
	h.w.T.Helper()
	var left []string
	for _, dir := range []string{".outpost/run", ".processes"} {
		entries, err := os.ReadDir(filepath.Join(h.w.Dir, "modules", dir))
		if err != nil && !os.IsNotExist(err) {
			h.w.T.Fatal(err)
		}
		for _, entry := range entries {
			left = append(left, filepath.Join(dir, entry.Name()))
		}
	}
	return left
}

// leavesNothing fails when a process of the program, its run folder or its process record is still there.
func (h *programHome) leavesNothing(after string) {
	h.w.T.Helper()
	if left := h.leftOver(); len(left) != 0 {
		h.w.T.Errorf("after %s the outpost still holds %v", after, left)
	}
	if _, err := os.Stat(filepath.Join(h.ctl, "pids")); err != nil {
		return
	}
	for _, pid := range recordedPIDs(h.w.T, h.ctl) {
		if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
			h.w.T.Errorf("after %s process %d is still there (%v)", after, pid, err)
		}
	}
}

type programChannel struct {
	t        testing.TB
	home     *programHome
	stream   *bridge.BulkStream
	messages chan fromOutpost
	stderr   string
	token    string
}

func contentHash(content string) string {
	sum := sha256.Sum256([]byte(content))
	return hex.EncodeToString(sum[:])
}

func (h *programHome) open() *programChannel {
	h.w.T.Helper()
	channel, requests, err := h.conn.Open(context.Background(), "module-program", nil)
	if err != nil {
		h.w.T.Fatal(err)
	}
	p := &programChannel{t: h.w.T, home: h, stream: h.conn.Bulk(context.Background(), channel, requests), messages: make(chan fromOutpost, 100)}
	go func() {
		defer close(p.messages)
		lines := bufio.NewReader(p.stream)
		for {
			line, err := lines.ReadBytes('\n')
			if err != nil {
				return
			}
			var message fromOutpost
			if err := json.Unmarshal(line, &message); err != nil {
				p.t.Errorf("the outpost wrote %q: %v", line, err)
				return
			}
			p.messages <- message
		}
	}()
	return p
}

// start opens a channel and asks for the program, whose command is run.
func (h *programHome) start(run ...string) *programChannel {
	h.w.T.Helper()
	p := h.open()
	h.starts++
	p.token = fmt.Sprintf("t-%d", h.starts)
	files := []programFile{}
	for path, content := range h.files {
		mode := uint32(0o644)
		if strings.HasPrefix(path, "bin/") {
			mode = 0o755
		}
		files = append(files, programFile{Path: path, Hash: contentHash(content), Mode: mode})
	}
	p.send(map[string]any{"type": "start", "token": p.token, "profile": "p1", "module": "echo", "program": "main", "version": 1, "run": run, "files": files})
	return p
}

// attach goes on with the program of a channel that closed, after the last line that the home has.
func (h *programHome) attach(before *programChannel, got int) *programChannel {
	h.w.T.Helper()
	p := h.open()
	p.token, p.stderr = before.token, before.stderr
	p.send(map[string]any{"type": "attach", "token": p.token, "got": got, "err": len(p.stderr)})
	return p
}

func (p *programChannel) send(message map[string]any) {
	p.t.Helper()
	line, err := json.Marshal(message)
	if err != nil {
		p.t.Fatal(err)
	}
	if _, err := p.stream.Write(append(line, '\n')); err != nil {
		p.t.Fatalf("send %s: %v", line, err)
	}
}

func (p *programChannel) in(n int, line string) {
	p.t.Helper()
	p.send(map[string]any{"type": "in", "n": n, "line": line})
}

func (p *programChannel) stop() {
	p.t.Helper()
	p.send(map[string]any{"type": "stop"})
}

// next gives the outpost's next message that is not one of stderr or a receipt. It keeps the stderr and acknowledges it.
func (p *programChannel) next(want string) fromOutpost {
	p.t.Helper()
	for {
		message := p.any(want)
		switch message.Type {
		case "err":
			p.takeErr(message)
		case "got":
		case want:
			return message
		default:
			p.t.Fatalf("the outpost sent %+v, want %s", message, want)
		}
	}
}

func (p *programChannel) any(want string) fromOutpost {
	p.t.Helper()
	select {
	case message, open := <-p.messages:
		if !open {
			p.t.Fatalf("the channel closed, want %s", want)
		}
		return message
	case <-time.After(fakeagent.HangGuard):
		p.t.Fatalf("the outpost sent no %s within %s", want, fakeagent.HangGuard)
	}
	return fromOutpost{}
}

func (p *programChannel) takeErr(message fromOutpost) {
	p.t.Helper()
	if message.From != len(p.stderr) || message.To != message.From+len(message.Text) {
		p.t.Fatalf("stderr from %d to %d with %q, after %d bytes", message.From, message.To, message.Text, len(p.stderr))
	}
	p.stderr += message.Text
	if message.Text != "" && !strings.HasSuffix(p.stderr, "a last complaint\n") {
		_, _ = p.stream.Write(fmt.Appendf(nil, "{\"type\":\"got\",\"err\":%d}\n", message.To))
	}
}

func (p *programChannel) says(n int, line string) {
	p.t.Helper()
	if said := p.next("out"); said.N != n || said.Line != line {
		p.t.Fatalf("the outpost passed line %d %q on, want line %d %q", said.N, said.Line, n, line)
	}
}

// needs sends each file that the outpost asks for, which are those with the wanted paths.
func (p *programChannel) needs(want ...string) {
	p.t.Helper()
	asked := p.next("need").Hashes
	var paths []string
	for path, content := range p.home.files {
		if slices.Contains(asked, contentHash(content)) {
			paths = append(paths, path)
			p.sendFile(contentHash(content), content)
		}
	}
	slices.Sort(paths)
	if !slices.Equal(paths, want) || len(asked) != len(want) {
		p.t.Fatalf("the outpost needs %v, which are %v, want %v", asked, paths, want)
	}
}

func (p *programChannel) sendFile(hash, content string) {
	p.t.Helper()
	p.send(map[string]any{"type": "file", "hash": hash, "content": base64.StdEncoding.EncodeToString([]byte(content))})
}

const firstWords = "words: from home, kept: 0"

func (p *programChannel) started() int {
	p.t.Helper()
	pid := p.next("started").PID
	p.says(1, firstWords)
	return pid
}

func TestAnOutpostRunsAProgramForItsHomeAndPassesItsLinesOn(t *testing.T) {
	w := newWorld(t)
	w.closeWatchWindows()
	h := newProgramHome(t, w)

	first := h.start("./bin/echo")
	first.needs("bin/echo", "words.txt")
	pid := first.started()
	if alive := alivePIDs(t, h.ctl); !slices.Equal(alive, []int{pid}) {
		t.Fatalf("started names process %d, and the program runs as %v", pid, alive)
	}
	record := fmt.Sprintf(".processes/p1.echo.main-%d.json", pid)
	if held := h.leftOver(); !slices.Contains(held, record) || len(held) != 2 {
		t.Fatalf("while the program runs the outpost holds %v, want its run folder and %s", held, record)
	}
	for first.stderr != "a first complaint\n" {
		first.takeErr(first.any("err"))
	}
	first.in(1, "one")
	first.in(2, "complain")
	first.in(3, "three")
	first.says(2, "heard one")
	first.says(3, "heard complain")
	first.says(4, "heard three")
	for first.stderr != "a first complaint\nanother complaint\n" {
		if message := first.any("err"); message.Type == "err" {
			first.takeErr(message)
		}
	}
	first.in(4, "sent right before the stop")
	first.stop()
	first.says(5, "heard sent right before the stop")
	first.says(6, "closing")
	first.says(7, "goodbye")
	ended := first.next("ended")
	if ended.N != 8 || ended.Exit.Code == nil || *ended.Exit.Code != 0 {
		t.Errorf("the program ended as %+v, want number 8 and exit code 0", ended)
	}
	if want := "a first complaint\nanother complaint\na last complaint\n"; first.stderr != want {
		t.Errorf("before the end the home has the stderr %q, want %q", first.stderr, want)
	}
	h.leavesNothing("a stop")

	h.files["more.txt"] = "a file that is new"
	again := h.start("./bin/echo")
	again.needs("more.txt")
	again.started()
	again.in(1, "exit")
	if ended := again.next("ended"); ended.N != 2 || ended.Exit.Code == nil || *ended.Exit.Code != 3 {
		t.Errorf("the program that exits by itself ended as %+v, want number 2 and exit code 3", ended)
	}
	h.leavesNothing("the program's own exit")
}

func TestAnOutpostStartsAProgramAgainOnlyOnceItsEarlierProcessAndStartAreGone(t *testing.T) {
	w := newWorld(t)
	h := newProgramHome(t, w)
	gate := filepath.Join(h.ctl, "gate")
	if err := syscall.Mkfifo(gate, 0o644); err != nil {
		t.Fatal(err)
	}
	first := h.start("./bin/echo")
	first.needs("bin/echo", "words.txt")
	first.started()

	second := h.start("./bin/echo")
	first.says(2, "closing")
	third := h.start("./bin/echo")
	if refused := second.next("refused"); !strings.Contains(refused.Reason, "a later start") {
		t.Errorf("the start between two others was refused with %q", refused.Reason)
	}
	w.settle()
	if log := h.log(); log != "start" {
		t.Fatalf("while the first process ends the programs logged %q, want one start", log)
	}
	if err := os.WriteFile(gate, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	first.says(3, "goodbye")
	first.next("ended")
	third.started()
	if log := h.log(); log != "start goodbye start" {
		t.Errorf("the programs logged %q, want the second start after the first one's goodbye", log)
	}
	if err := os.Remove(gate); err != nil {
		t.Fatal(err)
	}
	third.stop()
	third.says(2, "closing")
	third.says(3, "goodbye")
	third.next("ended")
	h.leavesNothing("the last stop")
}

func TestAnOutpostHoldsAProgramWhoseChannelClosedAndGoesOnAfterWhatEachEndHas(t *testing.T) {
	w := newWorld(t)
	h := newProgramHome(t, w)
	first := h.start("./bin/echo")
	first.needs("bin/echo", "words.txt")
	first.started()
	first.in(1, "one")
	first.says(2, "heard one")
	_ = first.stream.Close()

	second := h.attach(first, 1)
	if attached := second.next("attached"); attached.Got != 1 {
		t.Errorf("the outpost names line %d as the home's last one, want 1", attached.Got)
	}
	second.in(1, "one")
	second.in(2, "two")
	second.says(2, "heard one")
	second.says(3, "heard two")
	second.in(3, "exit")
	if ended := second.next("ended"); ended.N != 4 {
		t.Errorf("the program's end has number %d, want 4", ended.N)
	}
	h.leavesNothing("the program's own exit")
	_ = second.stream.Close()

	third := h.attach(second, 3)
	third.next("attached")
	if ended := third.next("ended"); ended.N != 4 || ended.Exit.Code == nil || *ended.Exit.Code != 3 {
		t.Errorf("a home that has not acknowledged the end is told %+v, want number 4 and exit code 3", ended)
	}
	third.send(map[string]any{"type": "got", "n": 4})
	for range third.messages {
	}
	h.attach(third, 4).next("refused")
}

func TestAnOutpostKillsAProgramThatOutlivesItsStdinAlsoAfterItsChannelOrBridgeClosed(t *testing.T) {
	for _, c := range []struct {
		name string
		end  func(h *programHome, p *programChannel)
		told bool
	}{
		{name: "a stop", end: func(_ *programHome, p *programChannel) { p.stop() }, told: true},
		{name: "a stop for a program whose channel closed", end: func(h *programHome, p *programChannel) {
			_ = p.stream.Close()
			h.open().send(map[string]any{"type": "stop", "token": p.token})
		}},
		{name: "a stop whose bridge closes during the grace", end: func(h *programHome, p *programChannel) {
			armings := h.w.clock.Armings()
			p.stop()
			h.w.awaitArmedSince("module-program-stop", armings)
			_ = h.conn.Close()
			h.dial()
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			w := newWorld(t)
			h := newProgramHome(t, w)
			h.control("stubborn")
			p := h.start("./bin/echo")
			p.needs("bin/echo", "words.txt")
			pid := p.started()
			armings := w.clock.Armings()
			c.end(h, p)
			w.awaitArmedSince("module-program-stop", armings)
			if c.told {
				p.says(2, "closing")
				p.says(3, "staying")
			}
			w.elapse(3*time.Second - time.Millisecond)
			if alive := alivePIDs(t, h.ctl); !slices.Contains(alive, pid) {
				t.Fatalf("before the grace is over process %d has ended", pid)
			}
			w.elapse(time.Millisecond)
			if c.told {
				if ended := p.next("ended"); ended.N != 4 || ended.Exit.Signal == "" {
					t.Errorf("the killed program ended as %+v, want number 4 and a signal", ended)
				}
			}
			h.start("no-such-command").next("refused")
			h.leavesNothing(c.name)
		})
	}
}

func TestAnOutpostRefusesAProgramWhoseFileOrCommandIsNotWhatTheHomeNamed(t *testing.T) {
	w := newWorld(t)
	h := newProgramHome(t, w)
	changed := h.start("./bin/echo")
	changed.sendFile(changed.next("need").Hashes[0], "something else")
	if refused := changed.next("refused"); !strings.Contains(refused.Reason, "did not match its hash") {
		t.Errorf("a file that does not match its hash was refused with %q", refused.Reason)
	}
	h.leavesNothing("a file that does not match")

	missing := h.start("no-such-command")
	missing.needs("bin/echo", "words.txt")
	if refused := missing.next("refused"); !strings.Contains(refused.Reason, "no-such-command") {
		t.Errorf("a command that is not on the machine was refused with %q", refused.Reason)
	}
	h.leavesNothing("a missing command")
	if log := h.log(); log != "" {
		t.Errorf("a refused program ran: %q", log)
	}
}
