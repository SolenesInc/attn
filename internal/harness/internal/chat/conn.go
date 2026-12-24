package chat

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"slices"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
)

var ErrEnded = errors.New("chat: the agent ended")

type Agent struct {
	Host *harnesshost.Host
	ID   string
}

func (a Agent) dir() string { return a.Host.AgentDir(a.ID) }

func (a Agent) Journal() string { return a.Host.Incarnation() + "/" + a.ID }

func JournalOf(mark string) (incarnation, agent string, ok bool) {
	incarnation, agent, ok = strings.Cut(mark, "/")
	return incarnation, agent, ok && incarnation != "" && agent != ""
}

type Mapper interface {
	Spawn(ctx context.Context, s Spawning) (Spawn, error)
	Step(st *Step) error
	Working(ctx context.Context) (bool, error)
	Steers(ctx context.Context) (bool, error)
	Offered(agentConfig string) (current string, offered []string)
	ResolveModel(agentConfig, id string) string
}

type Spawning struct {
	Dir        string
	Agent      string
	Desired    chatlog.Desired
	DesiredGen int64
	Applied    chatlog.Applied
}

type Spawn struct {
	Argv, Env []string
	Dir       string
	Out       []string
	State     []byte
	Applied   *chatlog.Applied
}

type Activity struct {
	Working bool
	Turned  bool
}

type Received struct {
	End          int64
	At           int64
	Line         []byte
	Unterminated bool
	Exited       *Exit
}

type Exit struct {
	Code     int
	HostGone bool
	Stderr   string
	Read     int64
}

type Step struct {
	Head    chatlog.Head
	Desired chatlog.Desired
	Applied chatlog.Applied
	Agent   Agent
	Stored  []chatlog.Input
	Waiting []chatlog.Wait
	Held    []chatlog.Hold
	Got     []Received

	chat         *Chat
	clock        harness.Clock
	batch        chatlog.Batch
	answered     []int64
	wake         int64
	stopping     uint64
	activity     *Activity
	idle         *bool
	compacting   *bool
	compacted    []harness.Compaction
	modelCalls   []timedModelCall
	startRefusal string
}

type timedModelCall struct {
	at   int64
	call harness.ModelCall
}

func (s *Step) Now() int64 { return s.clock.Now().UnixMilli() }

func (s *Step) RefuseStart(reason string) { s.startRefusal = reason }

func (s *Step) SetState(state []byte) { s.batch.State = append([]byte{}, state...) }

func (s *Step) Wake(at int64) { s.wake = at }

func (s *Step) Stopping() bool { return s.stopping != 0 }

func (s *Step) Report(a Activity) { s.activity = &a }

func (s *Step) Compacting(c *Compaction) {
	open := c.Open()
	s.compacting = &open
}

func (s *Step) Compacted(input, failed string) {
	if input == "" {
		return
	}
	ev := harness.Compaction{Input: input, Result: harness.Compacted}
	if failed != "" {
		ev.Result, ev.Reason = harness.CompactionFailed, failed
	}
	s.compacted = append(s.compacted, ev)
}

func (s *Step) ModelCalled(at int64, call harness.ModelCall) {
	s.modelCalls = append(s.modelCalls, timedModelCall{at: at, call: call})
}

func (s *Step) Idle(idle bool) { s.idle = &idle }

func (s *Step) Ending() bool { return s.chat != nil && s.chat.leaving(s.Agent) }

func (s *Step) Stop() { s.chat.stopAgent(s.Agent) }

func (s *Step) Restart(again bool) { s.chat.restartAgent(s.Agent, again) }

func (s *Step) SetApplied(applied chatlog.Applied) {
	s.Applied = applied
	s.batch.Applied = new(applied)
}

func (s *Step) SetBackground(running []chatlog.BackgroundTask) { s.batch.Background = &running }

func (s *Step) SettleModel(harnessID harness.ID, model, effort string, notice *chatlog.Add) {
	s.Desired.Harness, s.Desired.Model, s.Desired.Effort = harnessID, model, effort
	s.batch.SettleModel = &chatlog.SettleModel{
		ExpectedGen: s.Head.DesiredGen,
		Harness:     harnessID,
		Model:       model,
		Effort:      effort,
		Notice:      notice,
	}
}

func (s *Step) Switching() bool { return s.chat.leavesFor(s.Head) != nil }

func (s *Step) inBotChat() bool {
	if s.chat == nil {
		return false
	}
	session := s.chat.h.host.Sessions().Get(s.chat.ID())
	return session != nil && session.Bot != nil
}

func (s *Step) NextSeq() int64 { return s.Head.OutSeq + int64(len(s.batch.Out)) + 1 }

func (s *Step) Send(line []byte) int64 {
	s.batch.Out = append(s.batch.Out, string(line))
	return s.Head.OutSeq + int64(len(s.batch.Out))
}

func (s *Step) Await(w chatlog.Wait) { s.batch.Waits = append(s.batch.Waits, w) }

func (s *Step) Answered(rpc int64) { s.answered = append(s.answered, rpc) }

func (s *Step) Hold(call string, request json.RawMessage) {
	s.batch.Hold = append(s.batch.Hold, chatlog.Hold{Call: call, Request: request})
}

func (s *Step) Release(call string) {
	if !s.Released(call) {
		s.batch.Released = append(s.batch.Released, call)
	}
}

func (s *Step) Released(call string) bool { return slices.Contains(s.batch.Released, call) }

func (s *Step) Holds() []chatlog.Hold { return slices.Concat(s.Held, s.batch.Hold) }

func (s *Step) Person() chatlog.Author { return s.chat.h.person() }

func (s *Step) Say(id, text string) {
	s.batch.Inputs = append(s.batch.Inputs, chatlog.Take{Input: chatlog.Input{ID: id, Author: s.Person(), Text: text, Turn: harness.Queue}})
}

func (s *Step) waiting() bool {
	for _, h := range s.batch.Hold {
		if !s.Released(h.Call) {
			return true
		}
	}
	for _, h := range s.Held {
		if h.Answer.Choice == "" && !s.Released(h.Call) {
			return true
		}
	}
	return false
}

func (s *Step) Change(changes ...chatlog.Change) {
	s.batch.Entries = append(s.batch.Entries, changes...)
}

func (s *Step) Input(changes ...chatlog.InputChange) {
	s.batch.Inputs = append(s.batch.Inputs, changes...)
}

func (s *Step) SetAgentSession(id string) { s.batch.AgentSession = id }

func (s *Step) SetAgentConfig(config string) { s.batch.AgentConfig = config }

func (s *Step) SetCaughtUp() { s.batch.CaughtUp = true }

func (s *Step) ForgetAgentSession() { s.batch.ForgetAgentSession = true }

type Conn struct {
	log      *chatlog.Chat
	agent    Agent
	mapper   Mapper
	chat     *Chat
	clock    harness.Clock
	wake     int64
	protocol chatdef.Protocol
}

func Open(log *chatlog.Chat, agent Agent, mapper Mapper) *Conn {
	return &Conn{log: log, agent: agent, mapper: mapper, clock: stepclock.Process()}
}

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
		head, err := c.log.Head(ctx)
		if err != nil {
			return err
		}
		if head.JournalEnded == c.agent.Journal() {
			if err := os.RemoveAll(c.agent.dir()); err != nil {
				return err
			}
			return ErrEnded
		}
		offset := int64(0)
		if head.Journal.Host == c.agent.Journal() {
			offset = head.Journal.Offset
		}
		journal := harnesshost.JournalPath(c.agent.dir())
		lines, err := ReadJournal(journal, offset, chatlog.MaxBatchLines)
		if errors.Is(err, os.ErrNotExist) {
			if offset > 0 {
				return ErrEnded
			}
			if !hostGone {
				return err
			}
			lines, err = nil, nil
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
		synthesizedHostGone := false
		if len(lines) == 0 && hostGone {
			lines = []JournalLine{{Kind: JournalExited, End: offset}}
			synthesizedHostGone = true
		}
		ended := false
		if len(lines) > 0 || head.Position != seen || c.due() {
			seen = head.Position
			if ended, err = c.step(ctx, lines, synthesizedHostGone); err != nil {
				return err
			}
		}
		if ended {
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
	var due <-chan time.Time
	if c.wake != 0 {
		alarm := c.clock.NewTimer(harness.ChatWakeTimer, time.UnixMilli(c.wake).Sub(c.clock.Now()))
		defer alarm.Stop()
		due = alarm.C()
	}
	committed := make(chan struct{})
	go func() {
		if _, err := c.log.Wait(waitCtx, seen); err == nil {
			close(committed)
		}
	}()
	select {
	case <-ctx.Done():
		return watch, false, ctx.Err()
	case <-watch.Wake:
	case <-committed:
	case <-due:
	case <-watch.Lost:
		watch.Close()
		return c.watch(ctx)
	}
	return watch, false, nil
}

func stampedAt(l JournalLine) int64 {
	return stepclock.Process().WallAt(time.UnixMilli(l.At)).UnixMilli()
}

func (c *Conn) step(ctx context.Context, lines []JournalLine, hostGone bool) (bool, error) {
	if c.chat != nil {
		if _, err := c.chat.syncDesired(ctx); err != nil {
			return false, err
		}
	}
	snap, err := c.log.ReadStep(ctx)
	if err != nil {
		return false, err
	}
	head := snap.Head
	step := &Step{Head: head, Desired: head.Desired, Applied: head.Applied, Agent: c.agent, Stored: snap.Stored, Waiting: snap.Waiting, Held: snap.Held, chat: c.chat, clock: c.clock}
	if c.chat != nil {
		step.stopping = c.chat.stopping()
	}
	var passed int64
	ended := false
	for _, l := range lines {
		switch l.Kind {
		case JournalToAgent:
			passed = max(passed, l.Seq)
		case JournalFromAgent, JournalUnterminated:
			step.Got = append(step.Got, Received{End: l.End, At: stampedAt(l), Line: l.Text, Unterminated: l.Kind == JournalUnterminated})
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
			step.Got = append(step.Got, Received{End: l.End, At: stampedAt(l), Exited: exit})
		}
	}
	if err := c.mapper.Step(step); err != nil {
		return false, err
	}
	batch := step.batch
	if len(lines) > 0 {
		batch.Journal = &chatlog.Mark{Host: c.agent.Journal(), Offset: lines[len(lines)-1].End}
	}
	batch.Passed, batch.Answered = passed, step.answered
	if ended {
		batch.JournalEnded = c.agent.Journal()
		batch.Out = nil
		batch.Waits = nil
		batch.Passed = head.OutSeq
		for _, w := range snap.Waiting {
			if !slices.Contains(step.answered, w.RPC) {
				batch.Answered = append(batch.Answered, w.RPC)
			}
		}
	}
	committing, committed := commitPoints(c.protocol)
	pausepoint.At(committing)
	crashpoint.At(committing)
	committedHead, err := c.log.Commit(ctx, batch)
	if err != nil {
		return false, fmt.Errorf("chat: commit journal to %d: %w", offsetOf(batch), err)
	}
	pausepoint.At(committed)
	crashpoint.At(committed)
	if ended {
		if err := os.RemoveAll(c.agent.dir()); err != nil {
			return false, err
		}
	}
	if c.chat != nil {
		for _, made := range step.modelCalls {
			c.chat.h.host.Events().ModelCalled(c.chat.id, time.UnixMilli(made.at), made.call)
		}
		switch {
		case step.startRefusal != "":
			c.chat.setStartRefusal(step.startRefusal)
		case committedAnswered(batch.Entries):
			c.chat.clearStartRefusal()
		}
		if hasRingRollback(batch.Inputs) {
			c.chat.drainRings(ctx)
		}
	}
	if step.idle != nil && c.chat != nil {
		c.chat.rest(c.agent, *step.idle)
		if *step.idle {
			c.chat.syncCompactTimer(ctx)
		} else {
			c.chat.disarmCompactTimer()
		}
	}
	if step.compacting != nil && !*step.compacting && c.chat != nil {
		c.chat.compaction(false)
	}
	if step.activity != nil && c.chat != nil {
		c.chat.report(committedHead, step.activity.Working, step.activity.Turned, step.waiting())
	}
	if step.compacting != nil && *step.compacting && c.chat != nil {
		c.chat.compaction(true)
	}
	if c.chat != nil {
		for _, ev := range step.compacted {
			c.chat.h.host.Events().Compaction(c.chat.id, ev)
		}
	}
	c.wake = step.wake
	if step.stopping != 0 && c.chat != nil {
		c.chat.stopped(step.stopping)
	}
	return ended, nil
}

func committedAnswered(entries []chatlog.Change) bool {
	for _, ch := range entries {
		if add, ok := ch.(chatlog.Add); ok {
			if end, ok := add.Data.(chatlog.End); ok && end.Outcome == chatlog.Answered {
				return true
			}
		}
	}
	return false
}

func hasRingRollback(inputs []chatlog.InputChange) bool {
	for _, ch := range inputs {
		switch ch := ch.(type) {
		case chatlog.Move:
			if ch.To == chatlog.InputWithdrawn || ch.To == chatlog.InputUnsent {
				return true
			}
		case chatlog.MarkUnsent:
			return true
		}
	}
	return false
}

func (c *Conn) due() bool { return c.wake != 0 && c.clock.Now().UnixMilli() >= c.wake }

func (c *Conn) read(ctx context.Context, head chatlog.Head, passed int64) (int64, error) {
	out, err := c.log.Outbox(ctx)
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
	out, err := c.log.Outbox(ctx)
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
		pausepoint.At(pausepoint.ChatLineWritten)
		sent = line.Seq
	}
	return sent, nil
}

func commitPoints(p chatdef.Protocol) (committing, committed string) {
	if p == chatdef.StreamJSON {
		return pausepoint.StreamJSONBatchCommitting, pausepoint.StreamJSONBatchCommitted
	}
	return pausepoint.ChatBatchCommitting, pausepoint.ChatBatchCommitted
}

func offsetOf(b chatlog.Batch) int64 {
	if b.Journal == nil {
		return -1
	}
	return b.Journal.Offset
}
