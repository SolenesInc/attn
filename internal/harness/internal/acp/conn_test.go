package acp

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/fakeagent"
	chatconn "github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyhost/ptyhosttest"
)

const clientEnv = "ATTN_ACP_TEST_CLIENT"

type clientSetup struct {
	ChatLog     string
	Chat        string
	DataRoot    string
	Instance    string
	Incarnation string
	Agent       string
	Until       string
}

const (
	untilTurnEnds  = "turn"
	untilAgentEnds = "end"
	turnEnded      = "turn-ended"
	hostGone       = "host gone"
)

// spikeClient makes the calls the spike made in claude-kill.journal and keeps each line the agent wrote as one
// entry, named by where the line ends in the journal.
type spikeClient struct{ chatconn.Mapper }

func (spikeClient) Step(st *chatconn.Step) error {
	s := newStep(st, nil)
	if s.Head.OutSeq == 0 && len(s.Got) == 0 {
		_, err := s.Call(acpconn.MethodInitialize, acpconn.InitializeParams{ProtocolVersion: acpconn.ProtocolVersion}, "")
		return err
	}
	settings := 0
	for _, w := range s.Waiting {
		if w.Method == acpconn.MethodSetConfigOption {
			settings++
		}
	}
	session := s.Head.AgentSession
	for _, got := range s.lines {
		if got.Exited != nil {
			text := strconv.Itoa(got.Exited.Code)
			if got.Exited.HostGone {
				text = hostGone
			}
			s.Change(chatlog.Add{ID: "exit", Data: chatlog.Notice{Event: chatlog.NoticeInterrupted, Text: text, At: got.At}})
			continue
		}
		s.Change(chatlog.Add{ID: "line-" + strconv.FormatInt(got.End, 10), Data: chatlog.Notice{Event: chatlog.NoticeContinued, Text: string(got.Line), At: got.At}})
		m := got.Message
		if m == nil {
			continue
		}
		if m.Method == acpconn.MethodRequestPermission {
			if err := s.Reply(*m.ID, acpconn.RequestPermissionResult{Outcome: acpconn.PermissionOutcome{Outcome: "selected", OptionID: "allow-once"}}); err != nil {
				return err
			}
		}
		if got.Answers == nil {
			continue
		}
		var err error
		switch got.Answers.Method {
		case acpconn.MethodInitialize:
			_, err = s.Call(acpconn.MethodSessionNew, acpconn.NewSessionParams{Cwd: "/scratch/repo", MCPServers: []acpconn.MCPServer{}}, "")
		case acpconn.MethodSessionNew:
			var created acpconn.NewSessionResult
			if created, err = acpconn.DecodeResult[acpconn.NewSessionResult](*m); err != nil {
				return err
			}
			session = created.SessionID
			s.SetAgentSession(session)
			for _, set := range [][2]string{{"model", "haiku"}, {"mode", "default"}} {
				if _, err = s.Call(acpconn.MethodSetConfigOption, acpconn.SetConfigOptionParams{SessionID: session, ConfigID: set[0], Value: set[1]}, ""); err != nil {
					return err
				}
			}
		case acpconn.MethodSetConfigOption:
			if settings--; settings == 0 {
				_, err = s.Call(acpconn.MethodSessionPrompt, acpconn.PromptParams{SessionID: session, Prompt: []acpconn.ContentBlock{acpconn.TextBlock("Write the file kill.txt with the text hi.")}}, "")
			}
		case acpconn.MethodSessionPrompt:
			s.Change(chatlog.Add{ID: turnEnded, Data: chatlog.End{Outcome: chatlog.Answered, At: got.At}})
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func TestACPClientProcess(t *testing.T) {
	raw := os.Getenv(clientEnv)
	if raw == "" {
		t.Skip("runs only as the client process of this package's connection tests")
	}
	var setup clientSetup
	if err := json.Unmarshal([]byte(raw), &setup); err != nil {
		t.Fatal(err)
	}
	log, err := chatlog.Open(setup.ChatLog)
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	hosts := harnesshost.New(harnesshost.Config{DataRoot: setup.DataRoot, DaemonInstanceID: setup.Instance})
	defer hosts.Close()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	host, err := hosts.Find(setup.Incarnation)
	if err != nil {
		t.Fatal(err)
	}
	chat := log.Chat(setup.Chat)
	ran := make(chan error, 1)
	go func() {
		ran <- chatconn.Open(chat, chatconn.Agent{Host: host, ID: setup.Agent}, spikeClient{}).Run(ctx)
	}()
	if setup.Until == untilAgentEnds {
		if err := <-ran; !errors.Is(err, chatconn.ErrEnded) {
			t.Fatalf("Run: %v, want ErrEnded", err)
		}
		return
	}
	for {
		read, err := chat.Changed(ctx, 0)
		if err != nil {
			t.Fatal(err)
		}
		if slices.ContainsFunc(read.Entries, func(e chatlog.Entry) bool { return e.ID == turnEnded }) {
			cancel()
			if err := <-ran; !errors.Is(err, context.Canceled) {
				t.Fatalf("Run: %v", err)
			}
			return
		}
		committed := make(chan error, 1)
		go func() {
			_, err := chat.Wait(ctx, read.Position)
			committed <- err
		}()
		select {
		case err := <-ran:
			t.Fatalf("Run ended before the turn did: %v", err)
		case err := <-committed:
			if err != nil {
				t.Fatal(err)
			}
		}
	}
}

type kill struct {
	at  string
	hit int
}

type world struct {
	t       *testing.T
	root    string
	setup   clientSetup
	host    *harnesshost.Host
	recv    string
	journal string
}

func newWorld(t *testing.T) *world {
	t.Helper()
	bin, fake := os.Getenv("ATTN_TEST_PTY_HOST"), os.Getenv("ATTN_FAKEAGENT_BIN")
	if bin == "" || fake == "" {
		t.Fatal("ATTN_TEST_PTY_HOST or ATTN_FAKEAGENT_BIN is unset: run this test through scripts/test-go.sh")
	}
	root := ptyhosttest.Root(t, "acp")
	w := &world{t: t, root: root, recv: filepath.Join(root, "received")}
	w.setup = clientSetup{
		ChatLog:  filepath.Join(root, "chatlog.db"),
		Chat:     "chat",
		DataRoot: filepath.Join(root, "data"),
		Instance: "test",
		Agent:    "chat-1",
	}
	recording := filepath.Join(root, "claude-kill.journal")
	if err := os.WriteFile(recording, spikeJournals(t)["claude-kill"], 0o600); err != nil {
		t.Fatal(err)
	}
	cfg := harnesshost.Config{DataRoot: w.setup.DataRoot, DaemonInstanceID: w.setup.Instance, Artifact: ptyhost.Artifact{ID: "test", Path: bin}}
	hosts := harnesshost.New(cfg)
	t.Cleanup(func() {
		hosts.Close()
		for _, r := range harnesshost.ReapDataDir(w.setup.DataRoot) {
			if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
				t.Errorf("harness host %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
			}
		}
	})
	agentBin := filepath.Join(root, "fake-acp-agent")
	if err := os.Symlink(fake, agentBin); err != nil {
		t.Fatal(err)
	}
	host, _, err := hosts.Start(context.Background(), harnesshost.Agent{
		ID:   w.setup.Agent,
		Argv: []string{agentBin, "--journal", recording, "--received", w.recv},
		Cwd:  root,
	})
	if err != nil {
		t.Fatal(err)
	}
	w.host = host
	w.setup.Incarnation = w.host.Incarnation()
	w.journal = harnesshost.JournalPath(w.host.AgentDir(w.setup.Agent))
	return w
}

// runClient runs the client process until it reaches until, or kills it at the kill's hit of its pause point.
func (w *world) runClient(until string, k *kill) {
	w.t.Helper()
	setup := w.setup
	setup.Until = until
	raw, err := json.Marshal(setup)
	if err != nil {
		w.t.Fatal(err)
	}
	cmd := exec.Command(os.Args[0], "-test.run=^TestACPClientProcess$", "-test.count=1")
	cmd.Env = append(os.Environ(), clientEnv+"="+string(raw))
	var killed chan struct{}
	if k != nil {
		socket := filepath.Join(w.root, "pause.sock")
		_ = os.Remove(socket)
		ln, err := net.Listen("unix", socket)
		if err != nil {
			w.t.Fatal(err)
		}
		defer ln.Close()
		cmd.Env = append(cmd.Env, pausepoint.EnvPoints+"="+k.at+pausepoint.Every, pausepoint.EnvSocket+"="+socket)
		killed = make(chan struct{})
		go killAt(ln, *k, killed)
	}
	out, err := cmd.CombinedOutput()
	if k == nil {
		if err != nil {
			w.t.Fatalf("client until %s: %v\n%s", until, err, out)
		}
		return
	}
	select {
	case <-killed:
	default:
		w.t.Fatalf("client ended before hit %d of %s: %v\n%s", k.hit, k.at, err, out)
	}
	var exit *exec.ExitError
	if !errors.As(err, &exit) || exit.Sys().(syscall.WaitStatus).Signal() != syscall.SIGKILL {
		w.t.Fatalf("client killed at %s: %v\n%s", k.at, err, out)
	}
}

func killAt(ln net.Listener, k kill, killed chan struct{}) {
	var once sync.Once
	for hits := 0; ; {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		name, pid, ok := strings.Cut(readLine(conn), " ")
		if ok && name == k.at {
			if hits++; hits == k.hit {
				if n, err := strconv.Atoi(pid); err == nil {
					once.Do(func() { close(killed) })
					_ = syscall.Kill(n, syscall.SIGKILL)
				}
				_, _ = io.Copy(io.Discard, conn)
				conn.Close()
				continue
			}
		}
		_, _ = fmt.Fprintln(conn, pausepoint.Release)
		conn.Close()
	}
}

func readLine(conn net.Conn) string {
	line, _ := bufio.NewReader(conn).ReadString('\n')
	return strings.TrimSpace(line)
}

func (w *world) agentLines() []string {
	w.t.Helper()
	lines, err := chatconn.ReadJournal(w.journal, 0, 1<<20)
	if err != nil {
		w.t.Fatal(err)
	}
	var said []string
	for _, l := range lines {
		if l.Kind == chatconn.JournalFromAgent {
			said = append(said, string(l.Text))
		}
	}
	return said
}

func (w *world) received() []string {
	w.t.Helper()
	data, err := os.ReadFile(w.recv)
	if err != nil {
		w.t.Fatal(err)
	}
	var shapes []string
	for _, line := range strings.Split(strings.TrimSuffix(string(data), "\n"), "\n") {
		m, err := acpconn.ParseMessage([]byte(line))
		if err != nil {
			w.t.Fatal(err)
		}
		shape := m.Method
		if m.IsResponse() {
			shape = "reply " + m.ID.String()
		}
		shapes = append(shapes, shape)
	}
	return shapes
}

func (w *world) log() (*chatlog.Log, *chatlog.Chat) {
	w.t.Helper()
	log, err := chatlog.Open(w.setup.ChatLog)
	if err != nil {
		w.t.Fatal(err)
	}
	w.t.Cleanup(func() { log.Close() })
	return log, log.Chat(w.setup.Chat)
}

func TestTheConnectionAppliesEachLineOnceAndPassesEachLineOnceThroughKills(t *testing.T) {
	w := newWorld(t)

	// Four kills in one turn: after the prompt went to the agent, before a read of the journal commits, after a
	// commit owes the agent a permission answer, and after that answer went to the agent.
	w.runClient(untilTurnEnds, &kill{at: pausepoint.ChatLineWritten, hit: 5})
	w.runClient(untilTurnEnds, &kill{at: pausepoint.ChatBatchCommitting, hit: 1})
	w.runClient(untilTurnEnds, &kill{at: pausepoint.ChatBatchCommitted, hit: 1})
	w.runClient(untilTurnEnds, &kill{at: pausepoint.ChatLineWritten, hit: 1})
	w.runClient(untilTurnEnds, nil)

	wantReceived := []string{acpconn.MethodInitialize, acpconn.MethodSessionNew, acpconn.MethodSetConfigOption,
		acpconn.MethodSetConfigOption, acpconn.MethodSessionPrompt, "reply 0"}
	if got := w.received(); !slices.Equal(got, wantReceived) {
		t.Fatalf("the agent read %q, want each line once: %q", got, wantReceived)
	}
	_, chat := w.log()
	read, err := chat.Page(context.Background(), 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	var applied []string
	for _, e := range read.Entries {
		if notice, ok := e.Data.(chatlog.Notice); ok {
			applied = append(applied, notice.Text)
		}
	}
	if said := w.agentLines(); !slices.Equal(applied, said) {
		t.Fatalf("the chat log applied %d lines, the agent said %d: every line once, in order\napplied %q\nsaid    %q", len(applied), len(said), applied, said)
	}
	if out, err := chat.Outbox(context.Background()); err != nil || len(out) != 0 {
		t.Fatalf("outbox %v, %v: want every line passed", out, err)
	}
	if waits, err := chat.Waiting(context.Background()); err != nil || len(waits) != 0 {
		t.Fatalf("waiting %v, %v: want every call answered", waits, err)
	}

	watch, err := w.host.Watch(context.Background(), w.setup.Agent)
	if err != nil {
		t.Fatal(err)
	}
	defer watch.Close()
	if err := w.host.Stop(context.Background(), w.setup.Agent); err != nil {
		t.Fatal(err)
	}
	for !w.exited() {
		<-watch.Wake
	}
	// Killed between committing the exit and removing the journal, the next client still ends.
	w.runClient(untilAgentEnds, &kill{at: pausepoint.ChatBatchCommitted, hit: 1})
	w.runClient(untilAgentEnds, nil)
	if _, err := os.Stat(w.host.AgentDir(w.setup.Agent)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the agent's folder after its end was read: %v, want it removed", err)
	}
	read, err = chat.Page(context.Background(), 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	if last := read.Entries[len(read.Entries)-1]; last.ID != "exit" {
		t.Fatalf("last entry %q, want the agent's exit", last.ID)
	}
	w.runClient(untilAgentEnds, nil)
}

func (w *world) exited() bool {
	w.t.Helper()
	lines, err := chatconn.ReadJournal(w.journal, 0, 1<<20)
	if err != nil {
		w.t.Fatal(err)
	}
	return len(lines) > 0 && lines[len(lines)-1].Kind == chatconn.JournalExited
}

func TestAChatWhoseHostDiesMidTurnAppliesWhatItsJournalHoldsAndEnds(t *testing.T) {
	w := newWorld(t)
	w.runClient(untilTurnEnds, &kill{at: pausepoint.ChatLineWritten, hit: 5})
	w.killHost()
	said := w.agentLines()

	w.runClient(untilAgentEnds, nil)
	_, chat := w.log()
	read, err := chat.Page(context.Background(), 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	var applied []string
	var last chatlog.Notice
	for _, e := range read.Entries {
		if notice, ok := e.Data.(chatlog.Notice); ok {
			applied, last = append(applied, notice.Text), notice
		}
	}
	if last.Text != hostGone {
		t.Fatalf("last notice %+v, want the end a gone host gives", last)
	}
	if applied = applied[:len(applied)-1]; !slices.Equal(applied, said) {
		t.Fatalf("applied %d lines, the journal holds %d: every line once, in order", len(applied), len(said))
	}
	if _, err := os.Stat(w.host.AgentDir(w.setup.Agent)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the agent's folder after its end was read: %v, want it removed", err)
	}
}

func (w *world) killHost() {
	w.t.Helper()
	pid := w.host.PID()
	if err := syscall.Kill(pid, syscall.SIGKILL); err != nil {
		w.t.Fatal(err)
	}
	if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
		w.t.Fatalf("host %d still runs: %v", pid, err)
	}
}
