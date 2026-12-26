package chat

import (
	"cmp"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/crashpoint"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

// retryAfter keeps a journal read or a commit that fails, and fails again at once, from spinning: no healthy chat
// ever waits it.
const retryAfter = time.Second

// idleAfter is how long a chat's agent runs on with nothing to do before it stops. Receipt (2026-12-20): an idle
// Claude chat's Claude Code 2.1.353 holds 145 MB and spends one 10 ms tick in 30 s, besides Claude Code's own cleanup
// sweep, 7 to 14 s of CPU once 10 minutes after it starts (claude-agent-acp's 2.1.337: 3.5 s), which no option turns
// off; coming back takes about 0.49 s; on seed s-bp96d3, 77% of 4,915 next prompts in 627 Claude Code sessions came
// within 15 minutes, each later minute adding under 0.5%.
const idleAfter = 15 * time.Minute

const (
	StopUnsent = "unsent"
	PageSize   = 64
)

type Chat struct {
	h     *Harness
	id    harness.SessionID
	log   *chatlog.Chat
	store *chatlog.Log

	mu           sync.Mutex
	syncMu       sync.Mutex
	agent        *Agent
	ending       bool
	again        bool
	serveStored  bool
	closing      bool
	idle         bool
	draining     map[string]bool
	stopAsked    uint64
	stopSent     uint64
	resting      stepclock.Timer
	compactTimer stepclock.Timer
	compactGen   uint64
	compactEnd   int64
	compactAt    time.Time

	startRefused atomic.Pointer[string]

	reportMu sync.Mutex
	reported int64
	// rested is the end of the newest run when the chat last came to rest, or when this daemon loaded the chat.
	rested     int64
	working    bool
	waiting    bool
	background bool
	compacting bool
}

const compactionTrigger = "auto"

func (c *Chat) ID() harness.SessionID { return c.id }

func (c *Chat) Log() *chatlog.Chat { return c.log }

func (c *Chat) epoch() string { return string(c.id) }

func (c *Chat) start(ctx context.Context) error {
	return c.startBatch(ctx, nil, chatlog.Batch{})
}

func (c *Chat) startBatch(ctx context.Context, launch *harness.LaunchRequest, extra chatlog.Batch) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closing {
		return errors.New("the chat is closing")
	}
	if c.agent != nil {
		c.wake()
		if len(extra.Inputs) > 0 || extra.CancelHolds || extra.StoppedAt != nil {
			if len(extra.Inputs) > 0 {
				if _, err := c.syncDesired(ctx); err != nil {
					return err
				}
			}
			if _, err := c.log.Commit(ctx, extra); err != nil {
				return err
			}
		}
		if launch != nil {
			_, err := os.Stat(launch.Dir)
			switch {
			case err == nil:
				c.restartLocked(*c.agent, true)
				return nil
			case !errors.Is(err, os.ErrNotExist):
				return err
			}
		}
		c.again = c.again || c.ending
		c.serveStored = true
		return nil
	}
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	if c.leavesFor(head) != nil {
		if len(extra.Inputs) > 0 || extra.CancelHolds || extra.StoppedAt != nil {
			if _, err := c.log.Commit(ctx, extra); err != nil {
				return err
			}
		}
		return c.parkLocked(ctx)
	}
	if held, err := c.holdLocked(ctx, head); err != nil {
		return err
	} else if !held {
		if len(extra.Inputs) > 0 {
			return c.notHeld(head)
		}
		return nil
	}
	if err := c.h.host.Sessions().RefuseStart(c.id); err != nil {
		return err
	}
	if head, err = c.syncDesired(ctx); err != nil {
		return err
	}
	hosts, err := c.h.deps.Hosts()
	if err != nil {
		return err
	}
	var dir string
	if launch != nil {
		dir = launch.Dir
	}
	if dir == "" {
		if session := c.h.host.Sessions().Get(c.id); session != nil {
			dir = session.Directory
		}
	}
	id, err := agentID(c.id)
	if err != nil {
		return err
	}
	spawn, err := c.h.mapper(c).Spawn(ctx, Spawning{
		Dir:        dir,
		Agent:      id,
		Desired:    head.Desired,
		DesiredGen: head.DesiredGen,
		Applied:    head.Applied,
	})
	if err != nil {
		return err
	}
	host, _, err := hosts.Start(ctx, harnesshost.Agent{ID: id, Argv: spawn.Argv, Env: spawn.Env, Cwd: spawn.Dir})
	if err != nil {
		return fmt.Errorf("start %s: %w", spawn.Argv[0], err)
	}
	agent := Agent{Host: host, ID: id}
	batch := extra
	batch.Journal = &chatlog.Mark{Host: agent.Journal()}
	batch.Out = spawn.Out
	batch.State = spawn.State
	batch.Applied = spawn.Applied
	if _, err := c.log.Commit(ctx, batch); err != nil {
		_ = host.Discard(c.h.host.Life().Context(), id)
		return err
	}
	c.agent = &agent
	c.h.host.Life().Go("chat", func() { c.run(agent) })
	return nil
}

func agentID(s harness.SessionID) (string, error) {
	b := make([]byte, 4)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return string(s) + "-" + hex.EncodeToString(b), nil
}

func (c *Chat) run(agent Agent) {
	ctx := c.h.host.Life().Context()
	for {
		err := c.conn(agent).Run(ctx)
		if errors.Is(err, ErrEnded) || ctx.Err() != nil {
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
		c.idle = false
		c.wake()
	}
	again, ending, serveStored, closing := c.again, c.ending, c.serveStored, c.closing
	c.ending, c.again, c.serveStored = false, false, false
	c.mu.Unlock()
	crashpoint.At(pausepoint.ChatAgentEnded)
	pausepoint.At(pausepoint.ChatAgentEnded)
	defer pausepoint.At(pausepoint.ChatAgentEndHandled)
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
		if ending || serveStored {
			if stored, err := c.log.Stored(ctx); err == nil && len(stored) > 0 {
				_ = c.serve(ctx)
				return
			}
		}
		if c.wasWorking() {
			c.report(head, false, true, false)
		}
		c.syncCompactTimer(ctx)
	}
}

func (c *Chat) conn(agent Agent) *Conn {
	return &Conn{log: c.log, agent: agent, mapper: c.h.mapper(c), chat: c, clock: c.h.host.Clock(), protocol: c.h.def.Protocol}
}

func (c *Chat) stopAgent(agent Agent) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.stopLocked(agent)
}

func (c *Chat) restartAgent(agent Agent, again bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.restartLocked(agent, again)
}

func (c *Chat) restartLocked(agent Agent, again bool) {
	c.again = c.again || again
	c.stopLocked(agent)
}

func (c *Chat) stopLocked(agent Agent) {
	c.ending = true
	c.wake()
	c.h.host.Life().Go("chatStop", func() {
		if err := c.endAgent(c.h.host.Life().Context(), agent); err != nil {
			c.h.host.Logf("%s: chat %s: stop agent %s: %v", c.h.def.ID(), c.id, agent.ID, err)
		}
	})
}

func (c *Chat) endAgent(ctx context.Context, agent Agent) error {
	if finish := c.h.def.Close; finish != nil {
		return agent.Host.Finish(ctx, agent.ID, *finish)
	}
	return agent.Host.Stop(ctx, agent.ID)
}

func (c *Chat) leaving(agent Agent) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.ending || c.agent == nil || c.agent.ID != agent.ID
}

func (c *Chat) rest(agent Agent, idle bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.agent != nil && c.agent.ID == agent.ID {
		c.idle = idle
	}
	if !idle || !c.h.def.MarksBackground || c.agent == nil || c.agent.ID != agent.ID || c.ending || c.closing {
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

func (c *Chat) wake() {
	if c.resting != nil {
		c.resting.Stop()
		c.resting = nil
	}
}

func (c *Chat) recover(ctx context.Context) error {
	head, err := c.log.Head(ctx)
	if err != nil {
		return err
	}
	if head.JournalEnded != "" && head.JournalEnded == head.Journal.Host {
		c.removeJournal(head.Journal.Host)
		return nil
	}
	incarnation, id, ok := JournalOf(head.Journal.Host)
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
	agent := Agent{Host: host, ID: id}
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.agent == nil {
		c.agent = &agent
		c.h.host.Life().Go("chat", func() { c.run(agent) })
	}
	return nil
}

// goOn starts an agent for the run that the last one left open, when no agent works on it. When none can start, such as
// on an outpost whose home is not connected yet, the run stays open for the next message.
func (c *Chat) goOn(ctx context.Context) error {
	c.mu.Lock()
	running := c.agent != nil
	c.mu.Unlock()
	if running {
		return nil
	}
	head, err := c.log.Head(ctx)
	if err != nil || head.JournalEnded == "" || head.JournalEnded != head.Journal.Host {
		return err
	}
	working, err := c.h.mapper(c).Working(ctx)
	if err != nil || !working {
		return err
	}
	return c.start(ctx)
}

func (c *Chat) reportRested(ctx context.Context) error {
	c.mu.Lock()
	running := c.agent != nil
	c.mu.Unlock()
	if running {
		return nil
	}
	if s := c.h.host.Sessions().Get(c.id); s == nil || s.State != protocol.SessionStateLaunching {
		return nil
	}
	head, err := c.log.Head(ctx)
	if err != nil || head.Journal.Host == "" {
		return err
	}
	c.report(head, false, false, false)
	return nil
}

func (c *Chat) close() {
	c.mu.Lock()
	c.closing = true
	c.stopCompactTimerLocked()
	agent := c.agent
	c.mu.Unlock()
	if agent != nil {
		c.stopAgent(*agent)
		return
	}
	c.remove(c.h.host.Life().Context())
}

func (c *Chat) remove(ctx context.Context) {
	c.disarmCompactTimer()
	c.settleRingsOnRemove(ctx)
	if head, err := c.log.Head(ctx); err == nil {
		c.removeJournal(head.Journal.Host)
	}
	if err := os.RemoveAll(c.Folder()); err != nil {
		c.h.host.Logf("%s: remove the files of chat %s: %v", c.h.def.ID(), c.id, err)
	}
	if err := c.store.Remove(ctx, string(c.id)); err != nil {
		c.h.host.Logf("%s: remove the log of chat %s: %v", c.h.def.ID(), c.id, err)
	}
	c.h.forget(c)
}

// Folder is where a mapper keeps files of the chat that are not in its log. It goes when the chat closes.
func (c *Chat) Folder() string { return filepath.Join(c.h.host.DataDir(), "chats", string(c.id)) }

func (c *Chat) removeJournal(mark string) {
	incarnation, id, ok := JournalOf(mark)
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

func (c *Chat) wasWorking() bool {
	c.reportMu.Lock()
	defer c.reportMu.Unlock()
	return c.working || c.waiting
}

func (c *Chat) report(head chatlog.Head, working, turned, waiting bool) {
	c.reportMu.Lock()
	defer c.reportMu.Unlock()
	position := head.Position
	if position <= 0 {
		return
	}
	background := !working && !waiting && len(head.Background) > 0
	if c.reported == 0 && !working && !turned && !waiting {
		if s := c.h.host.Sessions().Get(c.id); s != nil && restsAfterRestart(s.State) {
			c.reported, c.background = position, background
			return
		}
	}
	if c.reported != 0 && working == c.working && waiting == c.waiting && background == c.background && (position == c.reported || !turned) {
		return
	}
	backgroundEnded := c.background && !background && !turned
	c.reported, c.working, c.waiting, c.background = position, working, waiting, background
	ctx := c.h.host.Life().Context()
	event := harness.TurnEvent{Turn: harness.TurnEnded, Epoch: c.epoch(), Seq: uint64(position)}
	switch {
	case waiting:
		event.Turn = harness.TurnApproval
	case working:
		event.Turn = harness.TurnRunning
	case backgroundEnded:
		event.Stop = &harness.Stop{Left: &harness.Left{}}
	case turned || background:
		last, err := lastRun(ctx, c.log, false)
		unseen := false
		if err == nil {
			unseen, err = c.log.ShownEndAfter(ctx, c.rested)
		}
		c.rested = last.endSeq
		switch {
		case err != nil || last.end == nil:
		case turned && (last.end.Outcome == chatlog.Failed || last.end.NotStarted):
			event.Turn = harness.TurnFailed
		case background && last.end.Outcome.Completed():
			answered := last.end.Outcome == chatlog.Answered
			if answered {
				event.Said = &last.said
			}
			event.Stop = &harness.Stop{Left: &harness.Left{Running: backgroundWork(head.Background)}, Yielded: true, Classifies: answered}
		case turned && last.end.Outcome == chatlog.NoReply:
			event.Silent = !unseen
		}
	}
	c.h.host.Events().Turn(harness.FromSession(c.id), c.h.host.Clock().Wall(), event)
	if !working {
		pausepoint.At(pausepoint.ChatRunEndReported)
	}
}

// reportStarted reports the agent that started with nothing to do after one that did not start.
func (c *Chat) reportStarted(head chatlog.Head) {
	c.reportMu.Lock()
	defer c.reportMu.Unlock()
	if c.working || head.Position <= c.reported {
		return
	}
	c.reported = head.Position
	c.h.host.Events().Turn(harness.FromSession(c.id), c.h.host.Clock().Wall(), harness.TurnEvent{Turn: harness.TurnEnded, Epoch: c.epoch(), Seq: uint64(head.Position), Silent: true})
}

func restsAfterRestart(state protocol.SessionState) bool {
	return state == protocol.SessionStateIdle || state == protocol.SessionStateWaitingInput
}

func backgroundWork(tasks []chatlog.BackgroundTask) []protocol.BackgroundTask {
	work := make([]protocol.BackgroundTask, 0, len(tasks))
	for _, t := range tasks {
		work = append(work, protocol.BackgroundTask{ID: protocol.Ptr(t.ID), Kind: protocol.Ptr(string(t.Kind)), Description: protocol.Ptr(t.Description)})
	}
	return work
}

func (c *Chat) compaction(open bool) {
	c.reportMu.Lock()
	defer c.reportMu.Unlock()
	if open == c.compacting {
		return
	}
	c.compacting = open
	c.h.host.Events().Compacting(harness.FromSession(c.id), open, compactionTrigger)
}

func (c *Chat) stopping() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.stopAsked > c.stopSent {
		return c.stopAsked
	}
	return 0
}

func (c *Chat) stopped(asked uint64) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.stopSent = max(c.stopSent, asked)
}

func (c *Chat) holding(ctx context.Context, thePersons bool) (stoppedAt time.Time, holds bool, err error) {
	head, err := c.log.Head(ctx)
	if err != nil || head.StoppedAt == 0 {
		return time.Time{}, false, err
	}
	if thePersons {
		return time.Time{}, false, nil
	}
	at := time.UnixMilli(head.StoppedAt)
	return at, c.h.host.Clock().Now().Sub(at) < harness.StopHold, nil
}

func (c *Chat) startRefusal() string {
	if reason := c.startRefused.Load(); reason != nil {
		return *reason
	}
	return ""
}

func (c *Chat) setStartRefusal(reason string) {
	c.startRefused.Store(&reason)
}

func (c *Chat) clearStartRefusal() {
	c.startRefused.Store(nil)
}

func (c *Chat) settleRingsOnRemove(ctx context.Context) {
	var fallback []chatlog.Input
	for {
		stored, err := c.log.Stored(ctx)
		if err != nil {
			c.h.host.Logf("%s: chat %s: read stored inputs before remove: %v", c.h.def.ID(), c.id, err)
			break
		}
		var withdraw []chatlog.InputChange
		var rings []chatlog.Input
		for _, in := range stored {
			if in.Ring != nil {
				withdraw = append(withdraw, chatlog.Move{ID: in.ID, To: chatlog.InputWithdrawn})
				rings = append(rings, in)
			}
		}
		if len(withdraw) == 0 {
			break
		}
		_, err = c.log.Commit(ctx, chatlog.Batch{Inputs: withdraw})
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		if err != nil {
			c.h.host.Logf("%s: chat %s: withdraw stored rings before remove: %v", c.h.def.ID(), c.id, err)
			fallback = rings
		}
		break
	}
	c.drainRings(ctx)
	for _, in := range fallback {
		c.settleRing(in)
	}
}

func (c *Chat) drainRings(ctx context.Context) {
	unsettled, err := c.log.UnsettledRings(ctx)
	if err != nil {
		c.h.host.Logf("%s: chat %s: read unsettled rings: %v", c.h.def.ID(), c.id, err)
		return
	}
	for _, in := range unsettled {
		c.settleRing(in)
	}
}

func (c *Chat) settleRing(in chatlog.Input) {
	if in.Ring == nil {
		return
	}
	c.mu.Lock()
	if c.draining[in.ID] {
		c.mu.Unlock()
		return
	}
	if c.draining == nil {
		c.draining = map[string]bool{}
	}
	c.draining[in.ID] = true
	c.mu.Unlock()
	id, ring := in.ID, *in.Ring
	c.h.host.Events().Settled(id, ring, false, nil, func() { c.ringSettled(id) })
}

func (c *Chat) ringSettled(id string) {
	ctx := c.h.host.Life().Context()
	if ctx.Err() == nil {
		if _, err := c.log.Commit(ctx, chatlog.Batch{Inputs: []chatlog.InputChange{chatlog.SettleRing{ID: id}}}); err != nil {
			c.h.host.Logf("%s: chat %s: mark ring %s settled: %v", c.h.def.ID(), c.id, id, err)
		}
	}
	c.mu.Lock()
	delete(c.draining, id)
	c.mu.Unlock()
}

func (c *Chat) runWorking(ctx context.Context) (bool, error) {
	if open, err := runOpen(ctx, c.log); err != nil || open {
		return open, err
	}
	return c.h.mapper(c).Working(ctx)
}

func (c *Chat) tookAs(ctx context.Context, turn harness.TurnUse) (harness.TurnUse, error) {
	switch turn {
	case harness.Queue:
		return harness.Queue, nil
	case harness.Steer:
		joins, err := c.h.mapper(c).Steers(ctx)
		if err != nil || !joins {
			return harness.Queue, err
		}
		alone, err := c.compactsAlone(ctx)
		if err != nil || alone {
			return harness.Queue, err
		}
		return harness.Steer, nil
	}
	running, err := c.runWorking(ctx)
	if err != nil {
		return harness.Queue, err
	}
	stored, err := c.log.Stored(ctx)
	if err != nil {
		return harness.Queue, err
	}
	if !running || FirstInterrupt(stored) != nil {
		return harness.Queue, nil
	}
	return harness.Interrupt, nil
}

func (c *Chat) compactsAlone(ctx context.Context) (bool, error) {
	newest, err := c.log.Page(ctx, 0, 1)
	if err != nil || len(newest.Entries) == 0 {
		return false, err
	}
	n, ok := newest.Entries[0].Data.(chatlog.Notice)
	return ok && n.Compacting() && n.Compaction.Trigger != chatlog.CompactFull, nil
}

func (c *Chat) interrupt(ctx context.Context, request string, target *protocol.ChatStopTarget) error {
	stop := "stop/" + request
	for {
		if _, done, err := c.log.Entry(ctx, stop); err != nil || done {
			return err
		}
		if target != nil && target.Conversation != string(c.id) {
			return harness.ErrStopTargetOver
		}
		inputs, err := c.log.Stored(ctx)
		if err != nil {
			return err
		}
		running, err := c.runWorking(ctx)
		if err != nil {
			return err
		}
		now := c.Now()
		notice := chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: ptr(c.h.person()), RequestID: request, At: now}
		var moved []chatlog.InputChange
		var compacts []string
		for _, in := range inputs {
			moved = append(moved, chatlog.Move{ID: in.ID, To: chatlog.InputWithdrawn})
			if in.Compact != "" {
				compacts = append(compacts, in.ID)
			} else {
				notice.Withdrawn = append(notice.Withdrawn, chatlog.Withdrawn{Input: in.ID, Author: in.Author, Text: cmp.Or(in.Shown, in.Text), Pictures: in.Pictures})
			}
		}
		batch := chatlog.Batch{
			Inputs:      moved,
			Entries:     []chatlog.Change{chatlog.Add{ID: stop, Data: notice}},
			CancelHolds: true,
			StoppedAt:   &now,
		}
		if target != nil {
			batch.Running = ptr(int64(target.Entry))
		} else {
			if !running && len(moved) == 0 {
				return nil
			}
			c.mu.Lock()
			c.stopAsked++
			c.mu.Unlock()
		}
		_, err = c.log.Commit(ctx, batch)
		if errors.Is(err, chatlog.ErrNotRunning) {
			return harness.ErrStopTargetOver
		}
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		if err != nil {
			return err
		}
		c.drainRings(ctx)
		for _, id := range compacts {
			c.h.host.Events().Compaction(c.id, harness.Compaction{Input: id, Result: harness.CompactionFailed, Reason: "stopped"})
		}
		return nil
	}
}

func (c *Chat) place(ctx context.Context, card harness.Card) (string, error) {
	id := chatlog.CardEntry + rand.Text()
	if card.Key != "" {
		id = chatlog.CardEntry + card.Key
		if _, placed, err := c.log.Entry(ctx, id); err != nil || placed {
			return id, err
		}
	}
	_, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{chatlog.Place{ID: id, Card: chatlog.Card{
		Module: card.Module, Screen: card.Screen, Subject: card.Subject, Text: card.Text, At: c.Now(),
	}}}})
	return id, err
}

func (c *Chat) serve(ctx context.Context) error {
	err := c.start(ctx)
	if err != nil {
		c.startFailed(ctx, err)
	}
	return err
}

func (c *Chat) startFailed(ctx context.Context, reason error) {
	c.h.host.Logf("%s: chat %s: start its agent: %v", c.h.def.ID(), c.id, reason)
	stored, err := c.log.Stored(ctx)
	if err != nil {
		return
	}
	open, err := runOpen(ctx, c.log)
	if err != nil {
		return
	}
	comp, err := openCompaction(ctx, c.log)
	if err != nil || !open && comp == nil && len(stored) == 0 {
		return
	}
	var b chatlog.Batch
	unsent := NotStarted(c.h.def.ID(), reason.Error())
	message := unsent.Why()
	if comp != nil {
		b.Entries = append(b.Entries, comp.failed(message))
	}
	if open || comp.InputID() != "" {
		head, err := c.log.Head(ctx)
		if err != nil {
			return
		}
		cut := chatlog.End{Outcome: chatlog.CutShort, NotStarted: true, Message: unsent.Message, Harness: unsent.Harness, Shows: head.Applied.Shows, At: c.Now()}
		if !open {
			cut.Outcome, cut.NotStarted, cut.Message = chatlog.Answered, false, ""
		}
		b.Entries = append(b.Entries, chatlog.Add{ID: "end/after/" + head.Journal.Host, Data: cut})
	}
	inputs, entries := Unsent(stored, unsent, c.Now())
	b.Inputs, b.Entries = inputs, append(b.Entries, entries...)
	head, err := c.log.Commit(ctx, b)
	if err != nil {
		c.h.host.Logf("%s: chat %s: show that its agent could not start: %v", c.h.def.ID(), c.id, err)
		return
	}
	hasNonIdle, hasRing := open || comp.InputID() != "", false
	for _, in := range stored {
		if in.Compact != chatlog.CompactIdle {
			hasNonIdle = true
		}
		if in.Ring != nil {
			hasRing = true
		}
	}
	if hasRing {
		c.setStartRefusal(message)
		c.drainRings(ctx)
	}
	c.compaction(false)
	if hasNonIdle {
		c.report(head, false, true, false)
	}
	failed := []string{comp.InputID()}
	for _, in := range stored {
		if in.Compact != "" {
			failed = append(failed, in.ID)
		}
	}
	for _, id := range failed {
		if id != "" {
			c.h.host.Events().Compaction(c.id, harness.Compaction{Input: id, Result: harness.CompactionFailed, Reason: message})
		}
	}
}

const firstStart = "end/start"

// showNotStarted shows at the entry id that the chat's agent did not start, with no words waiting for it.
func (c *Chat) showNotStarted(ctx context.Context, id string, reason error) error {
	c.h.host.Logf("%s: chat %s: start its agent: %v", c.h.def.ID(), c.id, reason)
	end := NotStarted(c.h.def.ID(), reason.Error())
	end.At = c.Now()
	_, shown, err := c.log.Entry(ctx, id)
	if err != nil {
		return err
	}
	var entry chatlog.Change = chatlog.Add{ID: id, Data: end}
	if shown {
		entry = chatlog.Set{ID: id, Data: end}
	}
	head, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{entry}})
	if err != nil {
		return err
	}
	c.report(head, false, true, false)
	return nil
}

// startAgain starts the agent that did not start at the entry failed, which no words waited for.
func (c *Chat) startAgain(ctx context.Context, failed string, notice chatlog.Change) error {
	if err := c.start(ctx); err != nil {
		return errors.Join(err, c.showNotStarted(ctx, failed, err))
	}
	head, err := c.log.Commit(ctx, chatlog.Batch{Entries: []chatlog.Change{notice}, StoppedAt: ptr(int64(0))})
	if errors.Is(err, chatlog.ErrConflict) {
		return errContinuedAlready
	}
	if err != nil {
		return err
	}
	c.reportStarted(head)
	return nil
}

var errContinuedAlready = errors.New("the chat's last run was continued already")

// NotStarted ends the run of words that no agent read, because id's agent did not start.
func NotStarted(id harness.ID, why string) chatlog.End {
	return chatlog.End{Outcome: chatlog.Failed, StopReason: StopUnsent, NotStarted: true, Message: why, Harness: string(id)}
}

// Unsent gives back each stored input, whose run ends as end says.
func Unsent(stored []chatlog.Input, end chatlog.End, at int64) ([]chatlog.InputChange, []chatlog.Change) {
	end.At = at
	var inputs []chatlog.InputChange
	var entries []chatlog.Change
	for _, in := range stored {
		inputs = append(inputs, chatlog.Move{ID: in.ID, To: chatlog.InputUnsent})
		if in.Compact != "" {
			entries = append(entries, chatlog.Add{ID: "n/unsent/c/" + in.ID, Data: chatlog.Notice{Event: chatlog.NoticeCompactionFailed, Compaction: &chatlog.Compaction{Trigger: in.Compact, Message: end.Why()}, At: at}})
			continue
		}
		entries = append(entries,
			handed(in, false, at),
			chatlog.Add{ID: "end/" + in.ID, Data: end})
	}
	return inputs, entries
}

func (c *Chat) resume(ctx context.Context) error {
	working, err := c.h.mapper(c).Working(ctx)
	if err != nil {
		return err
	}
	if working {
		return errors.New("the chat is working")
	}
	run, err := lastRun(ctx, c.log, true)
	if err != nil {
		return err
	}
	if run.end == nil || run.end.Outcome.Completed() {
		return errors.New("the chat's last run did not end short of an answer")
	}
	speech, err := c.log.SpeechBefore(ctx, run.endSeq)
	if err != nil {
		return err
	}
	id := "continue/" + run.endID
	notice := chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeContinued, Author: ptr(c.h.person()), ByAttn: speech.ByAttn(), At: c.Now()}}
	if run.end.StopReason == StopUnsent && len(run.prompt) == 0 {
		c.clearStartRefusal()
		return c.startAgain(ctx, run.endID, notice)
	}
	inputs := []chatlog.Input{{ID: id, Author: attnAuthor, Turn: harness.Queue, Text: run.facts(), From: &fromAttn}}
	if run.end.StopReason == StopUnsent {
		inputs = run.resend(id)
	}
	var taken []chatlog.InputChange
	for _, in := range inputs {
		taken = append(taken, chatlog.Take{Input: in})
	}
	_, err = c.log.Commit(ctx, chatlog.Batch{
		Inputs:    taken,
		Entries:   []chatlog.Change{notice},
		StoppedAt: ptr(int64(0)),
	})
	if errors.Is(err, chatlog.ErrConflict) {
		return errContinuedAlready
	}
	if err != nil {
		return err
	}
	c.clearStartRefusal()
	return c.serve(ctx)
}

func (c *Chat) Now() int64 { return c.h.host.Clock().Now().UnixMilli() }

func (c *Chat) approve(ctx context.Context, call string, a harness.Approval) error {
	answer := chatlog.Answer{Call: call, Words: a.Words}
	switch a.Choice {
	case harness.ApproveNow:
		answer.Choice = chatlog.ChoiceNow
	case harness.ApproveSession:
		answer.Choice = chatlog.ChoiceSession
	case harness.ApproveAlways:
		answer.Choice = chatlog.ChoiceAlways
	case harness.ApproveRefuse:
		answer.Choice = chatlog.ChoiceRefuse
	default:
		return fmt.Errorf("a chat takes no answer %q", a.Choice)
	}
	for {
		held, err := c.log.Held(ctx)
		if err != nil {
			return err
		}
		i := slices.IndexFunc(held, func(h chatlog.Hold) bool { return h.Call == call })
		if i < 0 || held[i].Answer.Choice != "" {
			return c.answered(ctx, call, answer.Choice)
		}
		if answer.Rule == nil && (answer.Choice == chatlog.ChoiceSession || answer.Choice == chatlog.ChoiceAlways) {
			if answer.Rule, err = c.keepRules(ctx, call, protocol.ApprovalRuleScope(a.Choice), a.Patterns); err != nil {
				return err
			}
		}
		_, err = c.log.Commit(ctx, chatlog.Batch{Answers: []chatlog.Answer{answer}})
		if errors.Is(err, chatlog.ErrConflict) {
			continue
		}
		return err
	}
}

func (c *Chat) keepRules(ctx context.Context, call string, scope protocol.ApprovalRuleScope, patterns []string) (*protocol.ApprovalRule, error) {
	e, found, err := c.log.Entry(ctx, call)
	if err != nil {
		return nil, err
	}
	d, ok := e.Data.(chatlog.Call)
	if !found || !ok || d.Approval == nil || d.Approval.State != chatlog.ApprovalWaiting {
		return nil, fmt.Errorf("call %s waits on no answer", call)
	}
	if !offered(d.Approval, patterns) {
		return nil, fmt.Errorf("the card for call %s offers no choice %q", call, patterns)
	}
	made, err := c.h.host.ApprovalRules().Keep(ctx, c.id, scope, d.Approval.Tool, patterns)
	if err != nil {
		return nil, err
	}
	return &made[0], nil
}

func offered(a *chatlog.Approval, patterns []string) bool {
	return slices.ContainsFunc(a.Choices, func(choice []int) bool {
		shown := approvaljudge.Patterns(a.Commands, choice)
		return len(shown) == len(patterns) && !slices.ContainsFunc(patterns, func(p string) bool { return !slices.Contains(shown, p) })
	})
}

func (c *Chat) answered(ctx context.Context, call string, choice chatlog.ApprovalChoice) error {
	held, err := c.log.Held(ctx)
	if err != nil {
		return err
	}
	if i := slices.IndexFunc(held, func(h chatlog.Hold) bool { return h.Call == call }); i >= 0 && held[i].Answer.Choice == choice {
		return nil
	}
	e, found, err := c.log.Entry(ctx, call)
	if err != nil {
		return err
	}
	if d, ok := e.Data.(chatlog.Call); found && ok && d.Approval != nil && d.Approval.Choice == choice {
		return nil
	}
	return fmt.Errorf("call %s waits on no answer", call)
}

// fromAttn names attn itself as the source of its input.
var fromAttn = protocol.ChatFrom{Kind: protocol.ChatFromKindAttn, Name: "attn"}

var attnAuthor = chatlog.Author{ID: "attn", Name: "attn"}

func (h *Harness) person() chatlog.Author {
	login := strings.TrimSpace(os.Getenv("USER"))
	if login == "" {
		login = "you"
	}
	name := strings.TrimSpace(h.host.Setting(setting.YourName))
	if name == "" {
		name = login
	}
	return chatlog.Author{ID: login, Name: name}
}

func ptr[T any](v T) *T { return &v }

func FirstInterrupt(stored []chatlog.Input) *chatlog.Input {
	for i := range stored {
		if stored[i].Turn == harness.Interrupt {
			return &stored[i]
		}
	}
	return nil
}
