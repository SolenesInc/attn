package acp

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	chatconn "github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/stepclock"
)

// retryAfter keeps a journal read or a commit that fails, and fails again at once, from spinning: no healthy chat
// ever waits it.
const retryAfter = time.Second

// idleAfter is how long a chat's agent runs on with nothing to do before it stops. Receipt on seed s-bp96d3
// (2026-12-08): an idle Claude chat holds 306 MB, coming back takes about 1.05 s, and 77% of 4,915 next prompts in
// 627 Claude Code sessions came within 15 minutes, each later minute adding under 0.5%.
const idleAfter = 15 * time.Minute

type chat struct {
	h     *Harness
	id    harness.SessionID
	log   *chatlog.Chat
	store *chatlog.Log

	mu        sync.Mutex
	agent     *chatconn.Agent
	ending    bool
	again     bool
	closing   bool
	stops     map[string]bool
	stoppedAt time.Time
	resting   stepclock.Timer

	reportMu sync.Mutex
	reported int64
	working  bool
}

func (c *chat) epoch() string { return string(c.id) }

func (c *chat) start(ctx context.Context, dir string, inputs []chatlog.InputChange) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closing {
		return errors.New("the chat is closing")
	}
	if c.agent != nil {
		c.wake()
		c.again = c.again || c.ending
		if len(inputs) == 0 {
			return nil
		}
		_, err := c.log.Commit(ctx, chatlog.Batch{Inputs: inputs})
		return err
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	if c.leavesFor(head) != nil {
		if len(inputs) > 0 {
			if _, err := c.log.Commit(ctx, chatlog.Batch{Inputs: inputs}); err != nil {
				return err
			}
		}
		return c.parkLocked(ctx)
	}
	if held, err := c.holdLocked(ctx, head); err != nil || !held {
		return err
	}
	hosts, err := c.h.deps.Hosts()
	if err != nil {
		return err
	}
	if dir == "" {
		if session := c.h.host.Sessions().Get(c.id); session != nil {
			dir = session.Directory
		}
	}
	executable, err := c.h.host.Executable(c.h.def.ID(), harness.Chat, c.h.def.Executable, "")
	if err != nil {
		return err
	}
	id, err := agentID(c.id)
	if err != nil {
		return err
	}
	argv := append([]string{executable}, c.h.def.Args...)
	env := c.h.agentEnv(executable, c.h.inAttn(c.id))
	host, _, err := hosts.Start(ctx, harnesshost.Agent{ID: id, Argv: argv, Env: env, Cwd: dir})
	if err != nil {
		return fmt.Errorf("start %s: %w", executable, err)
	}
	agent := chatconn.Agent{Host: host, ID: id}
	if _, err := c.log.Commit(ctx, chatlog.Batch{Inputs: inputs, Journal: &chatlog.Mark{Host: agent.Journal()}}); err != nil {
		_ = host.Stop(ctx, id)
		return err
	}
	c.agent = &agent
	c.h.host.Life().Go("acpChat", func() { c.run(agent) })
	return nil
}

func agentID(s harness.SessionID) (string, error) {
	b := make([]byte, 4)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return string(s) + "-" + hex.EncodeToString(b), nil
}

func (c *chat) run(agent chatconn.Agent) {
	ctx := c.h.host.Life().Context()
	for {
		err := chatconn.Open(c.log, agent, &handler{c: c, agent: agent, calls: map[string]chatlog.Call{}}).Run(ctx)
		if errors.Is(err, chatconn.ErrEnded) || ctx.Err() != nil {
			break
		}
		c.h.host.Logf("%s: chat %s: agent %s: %v", c.h.def.ID(), c.id, agent.ID, err)
		wait := c.h.host.Clock().NewTimer(harness.ChatRetryTimer, retryAfter)
		select {
		case <-ctx.Done():
			wait.Stop()
			return
		case <-wait.C():
		}
	}
	if ctx.Err() != nil {
		return
	}
	c.mu.Lock()
	if c.agent != nil && c.agent.ID == agent.ID {
		c.agent = nil
		c.wake()
	}
	again, closing := c.again, c.closing
	c.ending, c.again = false, false
	c.mu.Unlock()
	pausepoint.At(pausepoint.ACPAgentEnded)
	defer pausepoint.At(pausepoint.ACPAgentEndHandled)
	switch {
	case closing:
		c.remove(ctx)
	case again:
		_ = c.serve(ctx)
	default:
		head, err := c.log.Head(ctx)
		if err != nil {
			return
		}
		if c.leavesFor(head) != nil {
			_ = c.claim(ctx)
			return
		}
		if head.TakenFrom(c.h.def.ID()) {
			return
		}
		c.report(head.Position, false, true)
	}
}

func (c *chat) stopAgent(agent chatconn.Agent) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.stopLocked(agent)
}

func (c *chat) stopLocked(agent chatconn.Agent) {
	c.ending = true
	c.wake()
	c.h.host.Life().Go("acpChatStop", func() {
		if err := agent.Host.Stop(c.h.host.Life().Context(), agent.ID); err != nil {
			c.h.host.Logf("%s: chat %s: stop agent %s: %v", c.h.def.ID(), c.id, agent.ID, err)
		}
	})
}

func (c *chat) leaving(agent chatconn.Agent) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.ending || c.agent == nil || c.agent.ID != agent.ID
}

func (c *chat) rest(agent chatconn.Agent, idle bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if !idle || c.agent == nil || c.agent.ID != agent.ID || c.ending || c.closing {
		c.wake()
		return
	}
	if c.resting != nil {
		return
	}
	var timer stepclock.Timer
	timer = c.h.host.Clock().AfterFunc(harness.ChatIdleTimer, idleAfter, func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		if c.resting == timer {
			c.resting = nil
			c.stopLocked(agent)
		}
	})
	c.resting = timer
}

func (c *chat) wake() {
	if c.resting != nil {
		c.resting.Stop()
		c.resting = nil
	}
}

func (c *chat) recover(ctx context.Context) error {
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	incarnation, id, ok := chatconn.JournalOf(head.Journal.Host)
	if !ok {
		return nil
	}
	hosts, err := c.h.deps.Hosts()
	if err != nil {
		return err
	}
	host, err := hosts.Find(incarnation)
	if err != nil {
		return err
	}
	if _, err := os.Stat(host.AgentDir(id)); errors.Is(err, os.ErrNotExist) {
		return nil
	} else if err != nil {
		return err
	}
	agent := chatconn.Agent{Host: host, ID: id}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.agent == nil {
		c.agent = &agent
		c.h.host.Life().Go("acpChat", func() { c.run(agent) })
	}
	return nil
}

func (c *chat) close() {
	c.mu.Lock()
	c.closing = true
	agent := c.agent
	c.mu.Unlock()
	if agent != nil {
		c.stopAgent(*agent)
		return
	}
	c.remove(c.h.host.Life().Context())
}

func (c *chat) remove(ctx context.Context) {
	if head, err := c.log.Head(ctx); err == nil {
		c.removeJournal(head.Journal.Host)
	}
	if err := c.store.Remove(ctx, string(c.id)); err != nil {
		c.h.host.Logf("%s: remove the log of chat %s: %v", c.h.def.ID(), c.id, err)
	}
	c.h.forget(c)
}

func (c *chat) removeJournal(mark string) {
	incarnation, id, ok := chatconn.JournalOf(mark)
	if !ok {
		return
	}
	hosts, err := c.h.deps.Hosts()
	if err != nil {
		return
	}
	if host, err := hosts.Find(incarnation); err == nil {
		_ = os.RemoveAll(host.AgentDir(id))
	}
}

func (c *chat) report(position int64, working, turned bool) {
	c.reportMu.Lock()
	defer c.reportMu.Unlock()
	if position <= 0 || c.reported != 0 && working == c.working && (position == c.reported || !turned) {
		return
	}
	c.reported, c.working = position, working
	turn := harness.TurnEnded
	if working {
		turn = harness.TurnRunning
	}
	c.h.host.Events().Turn(harness.FromSession(c.id), c.h.host.Clock().Now(), harness.TurnEvent{Turn: turn, Epoch: c.epoch(), Seq: uint64(position)})
	if !working {
		pausepoint.At(pausepoint.ACPRunEndReported)
	}
}

func (c *chat) holding(thePersons bool) (stoppedAt time.Time, holds bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if thePersons {
		c.stoppedAt = time.Time{}
		return time.Time{}, false
	}
	return c.stoppedAt, !c.stoppedAt.IsZero() && c.h.host.Clock().Now().Sub(c.stoppedAt) < harness.StopHold
}

func (c *chat) resumeInput() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.stoppedAt = time.Time{}
}

func (c *chat) tookAs(ctx context.Context, turn harness.TurnUse) (harness.TurnUse, error) {
	if turn != harness.Interrupt {
		return harness.Queue, nil
	}
	running, err := runOpen(ctx, c.log)
	if err != nil {
		return harness.Queue, err
	}
	stored, err := c.log.Stored(ctx)
	if err != nil {
		return harness.Queue, err
	}
	if !running || firstInterrupt(stored) != nil {
		return harness.Queue, nil
	}
	return harness.Interrupt, nil
}

func (c *chat) interrupt(ctx context.Context, request string) error {
	c.mu.Lock()
	done := c.stops[request]
	if !done {
		c.stoppedAt = c.h.host.Clock().Now()
	}
	c.mu.Unlock()
	if done {
		return nil
	}
	for {
		inputs, err := c.log.Stored(ctx)
		if err != nil {
			return err
		}
		running, err := runOpen(ctx, c.log)
		if err != nil {
			return err
		}
		notice := chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: ptr(author(harness.VoiceUser)), RequestID: request, At: c.now()}
		var moved []chatlog.InputChange
		var rings []chatlog.Input
		for _, in := range inputs {
			moved = append(moved, chatlog.Move{ID: in.ID, To: chatlog.InputWithdrawn})
			notice.Withdrawn = append(notice.Withdrawn, chatlog.Withdrawn{Input: in.ID, Author: in.Author, Text: in.Text})
			if in.Ring != nil {
				rings = append(rings, in)
			}
		}
		if !running && len(moved) == 0 {
			return nil
		}
		_, err = c.log.Commit(ctx, chatlog.Batch{Inputs: moved, Entries: []chatlog.Change{chatlog.Add{ID: "stop/" + request, Data: notice}}})
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		if err != nil {
			c.resumeInput()
			return err
		}
		c.mu.Lock()
		c.stops[request] = true
		c.mu.Unlock()
		for _, in := range rings {
			c.h.host.Events().Settled(in.ID, *in.Ring, false, nil, nil)
		}
		return nil
	}
}

func (c *chat) serve(ctx context.Context) error {
	err := c.start(ctx, "", nil)
	if err != nil {
		c.startFailed(ctx, err)
	}
	return err
}

func (c *chat) startFailed(ctx context.Context, reason error) {
	c.h.host.Logf("%s: chat %s: start its agent: %v", c.h.def.ID(), c.id, reason)
	stored, err := c.log.Stored(ctx)
	if err != nil || len(stored) == 0 {
		return
	}
	var b chatlog.Batch
	at := c.now()
	for _, in := range stored {
		b.Inputs = append(b.Inputs, chatlog.Move{ID: in.ID, To: chatlog.InputSent})
		b.Entries = append(b.Entries,
			chatlog.Add{ID: "u/" + in.ID, Data: chatlog.User{Input: in.ID, Author: in.Author, Text: in.Text, At: at}},
			chatlog.Add{ID: "end/" + in.ID, Data: chatlog.End{Outcome: chatlog.Failed, StopReason: stopUnsent, Message: "attn could not start the agent: " + reason.Error(), At: at}})
	}
	head, err := c.log.Commit(ctx, b)
	if err != nil {
		c.h.host.Logf("%s: chat %s: show that its agent could not start: %v", c.h.def.ID(), c.id, err)
		return
	}
	c.report(head.Position, false, true)
}

func (c *chat) resume(ctx context.Context) error {
	waiting, err := c.log.Waiting(ctx)
	if err != nil {
		return err
	}
	if waitOn(waiting, acpconn.MethodSessionPrompt) != nil {
		return errors.New("the chat is working")
	}
	run, err := lastRun(ctx, c.log)
	if err != nil {
		return err
	}
	if run.end == nil || run.end.Outcome == chatlog.Answered {
		return errors.New("the chat's last run did not end short of an answer")
	}
	in := chatlog.Input{ID: "continue/" + run.endID, Author: author(harness.VoiceAttn), Turn: harness.Queue, Text: run.facts()}
	if run.end.StopReason == stopUnsent && run.user != nil {
		in.Author, in.Text = run.user.Author, run.user.Text
	}
	notice := chatlog.Add{ID: in.ID, Data: chatlog.Notice{Event: chatlog.NoticeContinued, Author: ptr(author(harness.VoiceUser)), At: c.now()}}
	_, err = c.log.Commit(ctx, chatlog.Batch{Inputs: []chatlog.InputChange{chatlog.Take{Input: in}}, Entries: []chatlog.Change{notice}})
	if errors.Is(err, chatlog.ErrConflict) {
		return errors.New("the chat's last run was continued already")
	}
	if err != nil {
		return err
	}
	c.resumeInput()
	return c.serve(ctx)
}

func (c *chat) now() int64 { return c.h.host.Clock().Now().UnixMilli() }

func author(voice harness.Voice) chatlog.Author {
	if voice == harness.VoiceUser {
		name := strings.TrimSpace(os.Getenv("USER"))
		if name == "" {
			name = "you"
		}
		return chatlog.Author{ID: name, Name: name}
	}
	return chatlog.Author{ID: "attn", Name: "attn"}
}

func ptr[T any](v T) *T { return &v }

func waitOn(waiting []chatlog.Wait, method string) *chatlog.Wait {
	for i := range waiting {
		if waiting[i].Method == method {
			return &waiting[i]
		}
	}
	return nil
}
