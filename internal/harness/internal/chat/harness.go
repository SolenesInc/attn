package chat

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/timeline"
)

type Deps struct {
	Hosts func() (*harnesshost.Hosts, error)
	Log   func() (*chatlog.Log, error)
}

type Harness struct {
	def    chatdef.Definition
	host   harness.Host
	deps   Deps
	mapper func(*Chat) Mapper

	mu    sync.Mutex
	chats map[harness.SessionID]*Chat
}

func New(def chatdef.Definition, host harness.Host, deps Deps, mapper func(*Chat) Mapper) *Harness {
	return &Harness{def: def, host: host, deps: deps, mapper: mapper, chats: map[harness.SessionID]*Chat{}}
}

var ErrOff = fmt.Errorf("chats are off: turn on %s", setting.ChatAgentsEnabled.Key)

func (h *Harness) Enabled() bool { return h.Off() == nil }

func (h *Harness) Off() error {
	if !setting.ParseBool(h.host.Setting(setting.ChatAgentsEnabled)) {
		return ErrOff
	}
	if f := h.def.Feature; f != nil && !setting.ParseBool(h.host.Setting(f)) {
		return fmt.Errorf("%s is off in chats: turn on %s", h.def.Harness.DisplayName, f.Key)
	}
	return nil
}

func (h *Harness) Facts() harness.AdapterFacts { return h.def.Facts() }

func (h *Harness) Health(context.Context) harness.Health {
	return h.host.ExecutableHealth(h.def.ID(), harness.Chat, h.def.Executable, h.Enabled())
}

func (h *Harness) Plan(req harness.LaunchRequest) (harness.Planned, error) {
	return harness.Planned{Lifetime: harness.InServer, Conversation: harness.ConversationIs(string(req.Session))}, nil
}

func (h *Harness) Launch(ctx context.Context, req harness.LaunchRequest) (harness.Command, error) {
	off := h.Off()
	if off != nil && !req.KeepsFailedStart {
		return harness.Command{}, off
	}
	c, err := h.chat(req.Session)
	if err != nil {
		return harness.Command{}, err
	}
	h.host.Sessions().BeginLaunch(req.Session, "", c.epoch(), "")
	if err := h.initDesired(ctx, c, req); err != nil {
		return harness.Command{}, err
	}
	var first []chatlog.InputChange
	if strings.TrimSpace(req.InitialPrompt) != "" {
		first = append(first, chatlog.Take{Input: chatlog.Input{ID: string(req.Session) + ":" + req.Lifecycle, Author: h.person(), Text: req.InitialPrompt, Turn: harness.Queue}})
	}
	err = off
	if err == nil {
		err = c.startBatch(ctx, &req, chatlog.Batch{Inputs: first})
	}
	if err != nil && req.KeepsFailedStart && ctx.Err() == nil {
		err = c.showNotStarted(ctx, firstStart, err)
	}
	return harness.Command{}, err
}

func (h *Harness) chat(s harness.SessionID) (*Chat, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if c := h.chats[s]; c != nil {
		return c, nil
	}
	log, err := h.deps.Log()
	if err != nil {
		return nil, err
	}
	kept := log.Chat(string(s))
	rested, err := kept.LastEnd(h.host.Life().Context())
	if err != nil {
		return nil, err
	}
	c := &Chat{h: h, id: s, log: kept, store: log, rested: rested, draining: map[string]bool{}}
	h.chats[s] = c
	return c, nil
}

func (h *Harness) forget(c *Chat) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.chats[c.id] == c {
		delete(h.chats, c.id)
	}
}

func (h *Harness) heldChat(s harness.SessionID) (*Chat, error) {
	if s == "" {
		return nil, harness.NoChat(s)
	}
	if err := h.Off(); err != nil {
		return nil, err
	}
	return h.chat(s)
}

func (h *Harness) Conversation(facts harness.SessionFacts) harness.Conversation {
	return conversation{h: h, session: facts.Session}
}

type conversation struct {
	h       *Harness
	session harness.SessionID
}

func (cv conversation) Deliver(ctx context.Context, in harness.Input) harness.Custody {
	c, err := cv.h.heldChat(cv.session)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	thePersons := in.Voice == harness.VoiceUser && in.Ring == nil
	stoppedAt, holds, err := c.holding(ctx, thePersons)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	if holds {
		return harness.Custody{Outcome: harness.Stopped, At: stoppedAt}
	}
	if thePersons {
		c.clearStartRefusal()
	} else if refusal := c.startRefusal(); refusal != "" {
		return harness.Custody{Outcome: harness.Deferred, Reason: refusal}
	}
	turn := in.Turn
	if in.Voice == harness.VoiceUser && turn == harness.Queue && !in.AfterTurn {
		turn = harness.Steer
	}
	if turn == harness.Steer {
		command, err := c.namesCommand(ctx, in.Text)
		if err != nil {
			return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
		}
		if command {
			turn = harness.Queue
		}
	}
	took, err := c.tookAs(ctx, turn)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	kept := took
	if turn == harness.Steer {
		kept = harness.Steer
	}
	var changes []chatlog.InputChange
	if (thePersons || in.Ask != "") && c.shouldCompactBeforeSend(ctx) {
		changes = append(changes, chatlog.Take{Input: chatlog.Input{ID: "return/" + in.ID, Author: attnAuthor, Turn: harness.Queue, Compact: chatlog.CompactReturn}})
	}
	pictures, err := c.log.KeepPictures(in.Pictures)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	author := attnAuthor
	if in.Voice == harness.VoiceUser {
		author = c.h.person()
	}
	taken := chatlog.Take{Input: chatlog.Input{ID: in.ID, Author: author, Text: in.Text, Pictures: pictures, Turn: kept, Ring: in.Ring, From: cameFrom(in), BotInstructions: in.BotInstructions, Ask: in.Ask, Shown: in.Shown}}
	changes = append(changes, taken)
	batch := chatlog.Batch{
		Inputs:      changes,
		CancelHolds: took == harness.Interrupt,
	}
	if thePersons {
		batch.StoppedAt = ptr(int64(0))
	}
	if in.Ring != nil {
		if err := c.startBatch(ctx, nil, batch); err != nil {
			return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
		}
		c.disarmCompactTimer()
		return harness.Custody{Outcome: harness.Taken, At: cv.h.host.Clock().Wall(), TookAs: took}
	}
	_, _ = c.syncDesired(ctx)
	if _, err := c.log.Commit(ctx, batch); err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	c.disarmCompactTimer()
	_ = c.serve(ctx)
	return harness.Custody{Outcome: harness.Taken, At: cv.h.host.Clock().Wall(), TookAs: took}
}

func cameFrom(in harness.Input) *protocol.ChatFrom {
	switch {
	case in.Voice == harness.VoiceUser:
		return nil
	case in.From == nil:
		return &fromAttn
	}
	return in.From
}

func (cv conversation) Compact(ctx context.Context, in harness.Input) harness.Custody {
	c, err := cv.h.heldChat(cv.session)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	thePersons := in.Voice == harness.VoiceUser && in.Ring == nil
	stoppedAt, holds, err := c.holding(ctx, thePersons)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	if holds {
		return harness.Custody{Outcome: harness.Stopped, At: stoppedAt}
	}
	taken := chatlog.Take{Input: chatlog.Input{ID: in.ID, Author: attnAuthor, Turn: harness.Queue, Compact: chatlog.CompactRequest}}
	batch := chatlog.Batch{Inputs: []chatlog.InputChange{taken}}
	if thePersons {
		c.clearStartRefusal()
		batch.StoppedAt = ptr(int64(0))
	}
	_, _ = c.syncDesired(ctx)
	if _, err := c.log.Commit(ctx, batch); err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	c.disarmCompactTimer()
	_ = c.serve(ctx)
	return harness.Custody{Outcome: harness.Taken, At: cv.h.host.Clock().Wall(), TookAs: harness.Queue}
}

func (cv conversation) CanCompact() error {
	if cv.session == "" {
		return harness.NoChat(cv.session)
	}
	return cv.h.Off()
}

func (h *Harness) End(ctx context.Context, e harness.Ending) {
	c, err := h.chat(e.Session)
	if err != nil {
		h.host.Logf("%s: end chat %s: %v", h.def.ID(), e.Session, err)
		return
	}
	if err := c.recover(ctx); err != nil {
		h.host.Logf("%s: find the agent of chat %s to end it: %v", h.def.ID(), e.Session, err)
	}
	c.close()
}

func (*Harness) Terminal(harness.TerminalID, harness.TerminalEvent) {}

func (*Harness) Start(context.Context) error { return nil }

func (h *Harness) Recover(ctx context.Context, point harness.RecoverPoint) {
	if point != harness.RecoverProcesses || !h.Enabled() {
		return
	}
	for _, session := range h.host.Sessions().List() {
		if string(session.Agent) != h.def.ID() || session.Kind != harness.Chat || h.host.Sessions().Remote(session.ID) {
			continue
		}
		c, err := h.chat(session.ID)
		if err == nil {
			h.host.Sessions().RestoreRun(session.ID, c.epoch())
			err = c.recover(ctx)
		}
		if err == nil {
			err = c.claim(ctx)
		}
		if err == nil {
			err = c.goOn(ctx)
		}
		if err == nil {
			err = c.reportRested(ctx)
		}
		if err == nil {
			c.syncCompactTimer(ctx)
			c.drainRings(ctx)
		}
		if err != nil {
			h.host.Logf("%s: recover chat %s: %v", h.def.ID(), session.ID, err)
		}
	}
}

func (*Harness) Released(string) {}

func (*Harness) Stop() {}

func (h *Harness) Conversations() harness.ConversationStore { return h }

func (*Harness) Check(_ context.Context, refs []harness.ConversationRef) map[harness.ConversationRef]harness.Availability {
	out := make(map[harness.ConversationRef]harness.Availability, len(refs))
	for _, ref := range refs {
		out[ref] = harness.Availability{Reason: "a chat's log goes when the chat closes"}
	}
	return out
}

func (*Harness) Prepare(context.Context, harness.ConversationRef) (bool, error) {
	return false, nil
}

func (*Harness) Admit(harness.ConversationRef) error { return nil }

func (*Harness) Version(harness.ConversationRef) string { return "" }

func (*Harness) Locate(harness.ConversationRef) string { return "" }

func (*Harness) IDFromPath(string) string { return "" }

func (h *Harness) Timeline(_ context.Context, s harness.SessionID) (courier.Source, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return nil, err
	}
	return timeline.Source(c.log, string(s), timeline.Harnesses{
		CompactThreshold: func(id, model string, window int64) int64 {
			return chatdef.CompactThreshold(id, model, window, h.host.Setting)
		},
		Permission: func(id string, picked protocol.ChatPermissionMode) *protocol.ChatPermission {
			def, known := chatdef.Of(id)
			if !known {
				return nil
			}
			return &protocol.ChatPermission{Mode: def.PermissionMode(picked), Modes: def.PermissionModes()}
		},
		Shows: c.Shows,
	}), nil
}

func (h *Harness) Rows(ctx context.Context, s harness.SessionID, q harness.RowsQuery) (json.RawMessage, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return nil, err
	}
	page, err := timeline.ReadRows(ctx, c.log, timeline.Query{From: int64(deref(q.From)), To: int64(deref(q.To)), Limit: deref(q.Limit), Work: protocol.Deref(q.Work), Waiting: q.Waiting})
	if err != nil {
		return nil, err
	}
	return json.Marshal(page)
}

func (h *Harness) Interrupt(ctx context.Context, s harness.SessionID, request string, target *protocol.ChatStopTarget) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	return c.interrupt(ctx, request, target)
}

func (h *Harness) Approve(ctx context.Context, s harness.SessionID, call string, a harness.Approval) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	return c.approve(ctx, call, a)
}

func (h *Harness) Place(ctx context.Context, s harness.SessionID, card harness.Card) (string, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return "", err
	}
	return c.place(ctx, card)
}

func (h *Harness) Continue(ctx context.Context, s harness.SessionID) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	return c.resume(ctx)
}

func (h *Harness) UserActed(ctx context.Context, s harness.SessionID) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	if _, err := c.log.Commit(ctx, chatlog.Batch{StoppedAt: ptr(int64(0))}); err != nil {
		return err
	}
	c.clearStartRefusal()
	return nil
}

func deref(n *int) int {
	if n == nil {
		return 0
	}
	return *n
}
