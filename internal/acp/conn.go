package acp

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
)

// RetryTimer names the wait before a chat opens its connection again after Run failed with an error other than ErrEnded.
const RetryTimer stepclock.Name = "acp-chat-retry"

// IdleTimer names the wait after which a chat's agent that has nothing to do stops.
const IdleTimer stepclock.Name = "acp-chat-idle"

// ErrEnded: the agent exited, or its host is gone, and the chat log holds everything its journal said.
var ErrEnded = errors.New("acp: the agent ended")

// Agent names one running harness command: the host it runs on and its id there.
type Agent struct {
	Host *harnesshost.Host
	ID   string
}

func (a Agent) dir() string { return a.Host.AgentDir(a.ID) }

// Journal names the agent's journal in chatlog.Mark.Host, so a chat's next agent reads its own journal from 0.
func (a Agent) Journal() string { return a.Host.Incarnation() + "/" + a.ID }

// JournalOf splits what Journal named into the host's incarnation and the agent's id.
func JournalOf(mark string) (incarnation, agent string, ok bool) {
	incarnation, agent, ok = strings.Cut(mark, "/")
	return incarnation, agent, ok && incarnation != "" && agent != ""
}

// Handler turns what the agent said into the chat log's changes and the lines attn owes the agent.
type Handler interface {
	// Step is called with each read of the journal and after each commit to the chat, its own included, so it must
	// add nothing when nothing changed. What it adds commits whole with the journal offset, or not at all and the same
	// lines come again.
	Step(*Step) error
}

// Received is one thing the journal recorded from the agent.
type Received struct {
	// End is the journal offset just past the line, unique for the agent's journal.
	End int64
	At  int64
	// Line is what the agent wrote. Message is nil when the line is no JSON-RPC.
	Line    []byte
	Message *Message
	// Answers is the call a response ends, when attn waits on it.
	Answers *chatlog.Wait
	// Exited is set on the last thing a journal records.
	Exited *Exit
}

type Exit struct {
	Code int
	// HostGone: the host died with the agent, so the journal has no exit line.
	HostGone bool
	Stderr   string
	// Read is the last outbox number the agent read: a call numbered past it never reached the agent.
	Read int64
}

// Step is one commit in the making.
type Step struct {
	Head    chatlog.Head
	Waiting []chatlog.Wait
	Got     []Received

	batch chatlog.Batch
}

// Call adds a request to the outbox and waits on it. Its JSON-RPC id is its outbox number, unique for the chat's
// life. input names the input the call carries, if any.
func (s *Step) Call(method string, params any, input string) (ID, error) {
	n := s.Head.OutSeq + int64(len(s.batch.Out)) + 1
	text, err := request(n, method, params)
	if err != nil {
		return ID{}, err
	}
	s.batch.Out = append(s.batch.Out, text)
	s.batch.Waits = append(s.batch.Waits, chatlog.Wait{RPC: n, Method: method, Input: input})
	return NumberID(n), nil
}

func (s *Step) Notify(method string, params any) error {
	return s.add(notification(method, params))
}

func (s *Step) Reply(id ID, value any) error {
	return s.add(result(id, value))
}

func (s *Step) ReplyError(id ID, code int, message string) error {
	return s.add(errorReply(id, code, message))
}

func (s *Step) add(text string, err error) error {
	if err != nil {
		return err
	}
	s.batch.Out = append(s.batch.Out, text)
	return nil
}

func (s *Step) Change(changes ...chatlog.Change) {
	s.batch.Entries = append(s.batch.Entries, changes...)
}

func (s *Step) Input(changes ...chatlog.InputChange) {
	s.batch.Inputs = append(s.batch.Inputs, changes...)
}

func (s *Step) SetAgentSession(id string) { s.batch.AgentSession = id }

// SetAgentConfig records the agent's own settings for the chat, as the JSON of the answer that named them.
func (s *Step) SetAgentConfig(config string) { s.batch.AgentConfig = config }

// SetCaughtUp records that the harness holding the chat was told what it was owed.
func (s *Step) SetCaughtUp() { s.batch.CaughtUp = true }

// Conn is attn's side of one agent's ACP connection. It keeps no state of its own: its offset, its outbox and the
// calls it waits on are in the chat log, so a Conn opened again carries on where the last one stopped.
type Conn struct {
	chat    *chatlog.Chat
	agent   Agent
	handler Handler
}

func Open(chat *chatlog.Chat, agent Agent, handler Handler) *Conn {
	return &Conn{chat: chat, agent: agent, handler: handler}
}

// Run reads the agent's journal into the chat log and passes the outbox to the agent until ctx ends or the agent
// does, when it removes the agent's journal and returns ErrEnded.
func (c *Conn) Run(ctx context.Context) error {
	watch, hostGone, err := c.watch(ctx)
	if err != nil {
		return err
	}
	defer func() {
		if watch != nil {
			watch.Close()
		}
	}()
	var sent int64
	seen := int64(-1)
	for {
		head, err := c.chat.Head(ctx)
		if err != nil {
			return err
		}
		offset := int64(0)
		if head.Journal.Host == c.agent.Journal() {
			offset = head.Journal.Offset
		}
		journal := harnesshost.JournalPath(c.agent.dir())
		lines, err := ReadJournal(journal, offset, chatlog.MaxBatchLines)
		if errors.Is(err, os.ErrNotExist) && offset > 0 {
			return ErrEnded
		}
		if err != nil {
			return err
		}
		if len(lines) == 0 && offset > 0 && exitedAt(journal, offset) {
			if err := os.RemoveAll(c.agent.dir()); err != nil {
				return err
			}
			return ErrEnded
		}
		if len(lines) == 0 && hostGone {
			lines = []JournalLine{{Kind: JournalExited, End: offset}}
		}
		ended := false
		if len(lines) > 0 || head.Position != seen {
			seen = head.Position
			if ended, err = c.step(ctx, head, lines, hostGone); err != nil {
				return err
			}
		}
		if ended {
			if err := os.RemoveAll(c.agent.dir()); err != nil {
				return err
			}
			return ErrEnded
		}
		if sent, err = c.send(ctx, sent); err != nil {
			return err
		}
		if len(lines) == chatlog.MaxBatchLines {
			continue
		}
		if watch, hostGone, err = c.wait(ctx, watch, seen); err != nil {
			return err
		}
	}
}

func (c *Conn) watch(ctx context.Context) (*harnesshost.Watch, bool, error) {
	watch, err := c.agent.Host.Watch(ctx, c.agent.ID)
	if errors.Is(err, harnesshost.ErrGone) {
		return nil, true, nil
	}
	return watch, false, err
}

func (c *Conn) wait(ctx context.Context, watch *harnesshost.Watch, seen int64) (*harnesshost.Watch, bool, error) {
	if watch == nil {
		return nil, true, nil
	}
	waitCtx, cancel := context.WithCancel(ctx)
	defer cancel()
	committed := make(chan struct{})
	go func() {
		if _, err := c.chat.Wait(waitCtx, seen); err == nil {
			close(committed)
		}
	}()
	select {
	case <-ctx.Done():
		return watch, false, ctx.Err()
	case <-watch.Wake:
	case <-committed:
	case <-watch.Lost:
		watch.Close()
		return c.watch(ctx)
	}
	return watch, false, nil
}

func (c *Conn) step(ctx context.Context, head chatlog.Head, lines []JournalLine, hostGone bool) (bool, error) {
	waiting, err := c.chat.Waiting(ctx)
	if err != nil {
		return false, err
	}
	byRPC := make(map[int64]chatlog.Wait, len(waiting))
	for _, w := range waiting {
		byRPC[w.RPC] = w
	}
	step := &Step{Head: head, Waiting: waiting}
	var passed int64
	var answered []int64
	ended := false
	for _, l := range lines {
		switch l.Kind {
		case JournalToAgent:
			passed = max(passed, l.Seq)
		case JournalFromAgent:
			got := Received{End: l.End, At: l.At, Line: l.Text}
			if m, err := ParseMessage(l.Text); err == nil {
				got.Message = &m
				if n, ok := responseNumber(m); ok {
					if w, waited := byRPC[n]; waited {
						got.Answers = &w
						answered = append(answered, n)
						delete(byRPC, n)
					}
				}
			}
			step.Got = append(step.Got, got)
		case JournalExited:
			ended = true
			read, err := c.read(ctx, head, passed)
			if err != nil {
				return false, err
			}
			exit := &Exit{Code: l.Code, HostGone: hostGone, Read: read}
			if e, err := harnesshost.ReadExit(c.agent.dir()); err == nil {
				exit.Stderr = e.Stderr
			}
			step.Got = append(step.Got, Received{End: l.End, At: l.At, Exited: exit})
		}
	}
	if err := c.handler.Step(step); err != nil {
		return false, err
	}
	batch := step.batch
	if len(lines) > 0 {
		batch.Journal = &chatlog.Mark{Host: c.agent.Journal(), Offset: lines[len(lines)-1].End}
	}
	batch.Passed, batch.Answered = passed, answered
	if ended {
		batch.Passed = head.OutSeq + int64(len(batch.Out))
		for n := range byRPC {
			batch.Answered = append(batch.Answered, n)
		}
	}
	pausepoint.At(pausepoint.ACPBatchCommitting)
	if _, err := c.chat.Commit(ctx, batch); err != nil {
		return false, fmt.Errorf("acp: commit journal to %d: %w", offsetOf(batch), err)
	}
	pausepoint.At(pausepoint.ACPBatchCommitted)
	return ended, nil
}

// read is the last outbox number the agent read: the host passes the outbox on in order, so the oldest line still in
// it is the first the agent has not read.
func (c *Conn) read(ctx context.Context, head chatlog.Head, passed int64) (int64, error) {
	out, err := c.chat.Outbox(ctx)
	if err != nil {
		return 0, err
	}
	read := head.OutSeq
	if len(out) > 0 {
		read = out[0].Seq - 1
	}
	return max(read, passed), nil
}

func (c *Conn) send(ctx context.Context, sent int64) (int64, error) {
	out, err := c.chat.Outbox(ctx)
	if err != nil {
		return sent, err
	}
	for _, line := range out {
		if line.Seq <= sent {
			continue
		}
		if _, err := c.agent.Host.Write(ctx, c.agent.ID, line.Seq, line.Text); err != nil {
			if errors.Is(err, harnesshost.ErrGone) || errors.Is(err, harnesshost.ErrAgentNotFound) || errors.Is(err, harnesshost.ErrAgentStopping) {
				return sent, nil
			}
			return sent, err
		}
		pausepoint.At(pausepoint.ACPLineWritten)
		sent = line.Seq
	}
	return sent, nil
}

func responseNumber(m Message) (int64, bool) {
	if !m.IsResponse() {
		return 0, false
	}
	return m.ID.Number()
}

func offsetOf(b chatlog.Batch) int64 {
	if b.Journal == nil {
		return -1
	}
	return b.Journal.Offset
}
