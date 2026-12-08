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
	"github.com/victorarias/attn/internal/harnesshost"
)

// retryAfter keeps a journal read or a commit that fails, and fails again at once, from spinning: no healthy chat
// ever waits it.
const retryAfter = time.Second

// chat is one attn chat over ACP: its log and the agent that runs it now, if one does.
type chat struct {
	h     *Harness
	id    harness.SessionID
	log   *chatlog.Chat
	store *chatlog.Log

	mu      sync.Mutex
	agent   *acpconn.Agent
	ending  bool
	again   bool
	closing bool
	stops   map[string]bool

	reportMu sync.Mutex
	reported int64
	working  bool
}

// epoch is the run the chat's monitor fences its turn reports on: the chat itself, so reports go on across agents.
func (c *chat) epoch() string { return string(c.id) }

// start stores inputs, and starts the chat's agent unless one runs.
func (c *chat) start(ctx context.Context, dir string, inputs []chatlog.InputChange) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closing {
		return errors.New("the chat is closing")
	}
	if c.agent != nil {
		c.again = c.again || c.ending
		if len(inputs) == 0 {
			return nil
		}
		_, err := c.log.Commit(ctx, chatlog.Batch{Inputs: inputs})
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
	executable, err := c.h.host.Executable(c.h.Facts(), "")
	if err != nil {
		return err
	}
	id, err := agentID(c.id)
	if err != nil {
		return err
	}
	argv := append([]string{executable}, c.h.def.Args...)
	env := append(append([]string(nil), c.h.host.LoginEnv()...), c.h.def.Env...)
	host, _, err := hosts.Start(ctx, harnesshost.Agent{ID: id, Argv: argv, Env: env, Cwd: dir})
	if err != nil {
		return fmt.Errorf("start %s: %w", executable, err)
	}
	agent := acpconn.Agent{Host: host, ID: id}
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

// run carries the agent's journal into the chat log until the agent ends.
func (c *chat) run(agent acpconn.Agent) {
	ctx := c.h.host.Life().Context()
	for {
		err := acpconn.Open(c.log, agent, &handler{c: c, agent: agent}).Run(ctx)
		if errors.Is(err, acpconn.ErrEnded) || ctx.Err() != nil {
			break
		}
		c.h.host.Logf("%s: chat %s: agent %s: %v", c.h.def.ID, c.id, agent.ID, err)
		wait := c.h.host.Clock().NewTimer(acpconn.RetryTimer, retryAfter)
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
	}
	again, closing := c.again, c.closing
	c.ending, c.again = false, false
	c.mu.Unlock()
	switch {
	case closing:
		c.remove(ctx)
	case again:
		if err := c.start(ctx, "", nil); err != nil {
			c.h.host.Logf("%s: chat %s: start its next agent: %v", c.h.def.ID, c.id, err)
		}
	default:
		if head, err := c.log.Head(ctx); err == nil {
			c.report(head.Position, false, true)
		}
	}
}

// stopAgent asks the agent to end; an input that comes before it has starts the next agent.
func (c *chat) stopAgent(agent acpconn.Agent) {
	c.mu.Lock()
	c.ending = true
	c.mu.Unlock()
	c.h.host.Life().Go("acpChatStop", func() {
		if err := agent.Host.Stop(c.h.host.Life().Context(), agent.ID); err != nil {
			c.h.host.Logf("%s: chat %s: stop agent %s: %v", c.h.def.ID, c.id, agent.ID, err)
		}
	})
}

func (c *chat) recover(ctx context.Context) error {
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	incarnation, id, ok := acpconn.JournalOf(head.Journal.Host)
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
	agent := acpconn.Agent{Host: host, ID: id}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.agent == nil {
		c.agent = &agent
		c.h.host.Life().Go("acpChat", func() { c.run(agent) })
	}
	return nil
}

// close ends the chat for good: its agent stops, and its log and journal go once the agent has ended.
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
		c.h.host.Logf("%s: remove the log of chat %s: %v", c.h.def.ID, c.id, err)
	}
	c.h.forget(c)
}

func (c *chat) removeJournal(mark string) {
	incarnation, id, ok := acpconn.JournalOf(mark)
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

// report tells attn how the chat stands at position: working while a run is open or input waits for a live agent.
// While the chat stays as it was, only a run that opened or ended (turned) is news.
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
}

// interrupt stops the chat's run as the person: the inputs it had not sent come back in one interrupted notice, and
// the agent's run is cancelled by the next step of its connection.
func (c *chat) interrupt(ctx context.Context, request string) error {
	c.mu.Lock()
	done := c.stops[request]
	c.mu.Unlock()
	if done {
		return nil
	}
	for {
		inputs, err := c.log.Stored(ctx)
		if err != nil {
			return err
		}
		waiting, err := c.log.Waiting(ctx)
		if err != nil {
			return err
		}
		running := waitOn(waiting, acpconn.MethodSessionPrompt) != nil
		notice := chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: ptr(author(harness.VoiceUser)), RequestID: request, At: c.now()}
		var moved []chatlog.InputChange
		for _, in := range inputs {
			moved = append(moved, chatlog.Move{ID: in.ID, To: chatlog.InputWithdrawn})
			notice.Withdrawn = append(notice.Withdrawn, chatlog.Withdrawn{Input: in.ID, Author: in.Author, Text: in.Text})
		}
		if !running && len(moved) == 0 {
			return nil
		}
		_, err = c.log.Commit(ctx, chatlog.Batch{Inputs: moved, Entries: []chatlog.Change{chatlog.Add{ID: "stop/" + request, Data: notice}}})
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		if err == nil {
			c.mu.Lock()
			c.stops[request] = true
			c.mu.Unlock()
		}
		return err
	}
}

// resume runs the chat again after a run that ended without an answer. A run that failed before its agent took its
// input sends that input again. Any other run sends what the log knows of it instead, because sending its input
// again runs its calls twice (F33).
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
	return c.start(ctx, "", nil)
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
