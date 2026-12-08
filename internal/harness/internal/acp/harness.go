// Package acp is the adapter for every harness command attn runs as an attn chat over ACP (D2): one harness for
// each Definition, with no code that knows which agent it runs.
package acp

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/courier"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/acpdef"
	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/timeline"
	"github.com/victorarias/attn/internal/transcript"
)

// Deps are what every chat harness of a daemon shares: its harness hosts and its chat log, each made on first use.
type Deps struct {
	Hosts func() (*harnesshost.Hosts, error)
	Log   func() (*chatlog.Log, error)
}

type Harness struct {
	def  acpdef.Definition
	host harness.Host
	deps Deps

	mu    sync.Mutex
	chats map[harness.SessionID]*chat
}

func New(def acpdef.Definition, host harness.Host, deps Deps) *Harness {
	return &Harness{def: def, host: host, deps: deps, chats: map[harness.SessionID]*chat{}}
}

var errOff = fmt.Errorf("chats over ACP are off: turn on %s", setting.ChatAgentsEnabled.Key)

func (h *Harness) enabled() bool { return setting.ParseBool(h.host.Setting(setting.ChatAgentsEnabled)) }

func (h *Harness) Facts() harness.Facts { return h.def.Facts() }

func (h *Harness) Health(context.Context) harness.Health {
	return h.host.ExecutableHealth(h.Facts(), h.enabled())
}

func (h *Harness) Models(context.Context) (harness.Models, error) {
	return harness.NoModelDiscovery, nil
}

func (h *Harness) Plan(req harness.LaunchRequest) (harness.Planned, error) {
	return harness.Planned{Lifetime: harness.InServer, Conversation: harness.ConversationIs(string(req.Session))}, nil
}

// Launch starts the chat's agent in the harness host, unless it runs, with the first prompt as the chat's first
// input, and runs nothing in a terminal.
func (h *Harness) Launch(ctx context.Context, req harness.LaunchRequest) (harness.Command, error) {
	if !h.enabled() {
		return harness.Command{}, errOff
	}
	c, err := h.chat(req.Session)
	if err != nil {
		return harness.Command{}, err
	}
	h.host.Sessions().BeginLaunch(req.Session, "", c.epoch(), "")
	var first []chatlog.InputChange
	if strings.TrimSpace(req.InitialPrompt) != "" {
		first = append(first, chatlog.Take{Input: chatlog.Input{ID: string(req.Session) + ":" + req.Lifecycle, Author: author(harness.VoiceUser), Text: req.InitialPrompt, Turn: harness.Queue}})
	}
	return harness.Command{}, c.start(ctx, req.Dir, first)
}

func (h *Harness) chat(s harness.SessionID) (*chat, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if c := h.chats[s]; c != nil {
		return c, nil
	}
	log, err := h.deps.Log()
	if err != nil {
		return nil, err
	}
	c := &chat{h: h, id: s, log: log.Chat(string(s)), store: log, stops: map[string]bool{}}
	h.chats[s] = c
	return c, nil
}

func (h *Harness) forget(c *chat) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.chats[c.id] == c {
		delete(h.chats, c.id)
	}
}

// heldChat is the chat of a session attn runs, or an error that says why it holds none.
func (h *Harness) heldChat(s harness.SessionID) (*chat, error) {
	if s == "" {
		return nil, harness.NoChat(s)
	}
	if !h.enabled() {
		return nil, errOff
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

// Deliver takes custody of the input (D6): the chat stores it under its id and sends it when the agent can take it.
func (cv conversation) Deliver(ctx context.Context, in harness.Input) harness.Custody {
	c, err := cv.h.heldChat(cv.session)
	if err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	taken := chatlog.Take{Input: chatlog.Input{ID: in.ID, Author: author(in.Voice), Text: in.Text, Turn: in.Turn}}
	if _, err := c.log.Commit(ctx, chatlog.Batch{Inputs: []chatlog.InputChange{taken}}); err != nil {
		return harness.Custody{Outcome: harness.Deferred, Reason: err.Error()}
	}
	if err := c.start(ctx, "", nil); err != nil {
		cv.h.host.Logf("%s: start the agent of chat %s for input %s: %v", cv.h.def.ID, cv.session, in.ID, err)
	}
	return harness.Custody{Outcome: harness.Taken, At: cv.h.host.Clock().Now()}
}

func (cv conversation) Compact(context.Context, harness.Input) harness.Custody {
	return harness.Custody{Outcome: harness.Rejected, Reason: cv.CanCompact().Error()}
}

func (cv conversation) CanCompact() error { return harness.NoCompaction(cv.h.def.ID) }

func (h *Harness) End(ctx context.Context, e harness.Ending) {
	c, err := h.chat(e.Session)
	if err != nil {
		h.host.Logf("%s: end chat %s: %v", h.def.ID, e.Session, err)
		return
	}
	if err := c.recover(ctx); err != nil {
		h.host.Logf("%s: find the agent of chat %s to end it: %v", h.def.ID, e.Session, err)
	}
	c.close()
}

func (*Harness) Terminal(harness.TerminalID, harness.TerminalEvent) {}

func (*Harness) Start(context.Context) error { return nil }

// Recover picks up each open chat's agent where the daemon left it: its journal is read from the stored offset.
func (h *Harness) Recover(ctx context.Context, point harness.RecoverPoint) {
	if point != harness.RecoverProcesses || !h.enabled() {
		return
	}
	for _, session := range h.host.Sessions().List() {
		if string(session.Agent) != h.def.ID || h.host.Sessions().Remote(session.ID) {
			continue
		}
		c, err := h.chat(session.ID)
		if err == nil {
			err = c.recover(ctx)
		}
		if err != nil {
			h.host.Logf("%s: recover chat %s: %v", h.def.ID, session.ID, err)
		}
	}
}

func (*Harness) SettingChanged(string) {}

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

func (h *Harness) Admit(ref harness.ConversationRef) error {
	return harness.HeldElsewhere(h.host.Sessions(), h.def.ID, ref.ID)
}

func (*Harness) Page(context.Context, harness.ConversationRef, string, int) (transcript.EventPage, error) {
	return transcript.EventPage{}, harness.ErrTranscriptUnavailable
}

func (*Harness) LastReply(context.Context, harness.ConversationRef, int) (string, error) {
	return "", nil
}

func (*Harness) Window(context.Context, harness.ConversationRef) (harness.AssistantWindow, bool) {
	return harness.AssistantWindow{}, false
}

func (*Harness) Activity(context.Context, harness.ConversationRef, string, string) (protocol.TranscriptActivityResult, error) {
	return protocol.TranscriptActivityResult{}, nil
}

func (*Harness) Version(harness.ConversationRef) string { return "" }

func (*Harness) Locate(harness.ConversationRef) string { return "" }

func (*Harness) IDFromPath(string) string { return "" }

func (h *Harness) Timeline(_ context.Context, s harness.SessionID) (courier.Source, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return nil, err
	}
	return timeline.Source(c.log, string(s)), nil
}

func (h *Harness) Rows(ctx context.Context, s harness.SessionID, q harness.RowsQuery) (json.RawMessage, error) {
	c, err := h.heldChat(s)
	if err != nil {
		return nil, err
	}
	page, err := timeline.ReadRows(ctx, c.log, timeline.Query{From: int64(deref(q.From)), To: int64(deref(q.To)), Limit: deref(q.Limit), Work: protocol.Deref(q.Work)})
	if err != nil {
		return nil, err
	}
	return json.Marshal(page)
}

func (h *Harness) Interrupt(ctx context.Context, s harness.SessionID, request string) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	return c.interrupt(ctx, request)
}

func (h *Harness) Continue(ctx context.Context, s harness.SessionID) error {
	c, err := h.heldChat(s)
	if err != nil {
		return err
	}
	return c.resume(ctx)
}

var errModelLater = errors.New("a chat over ACP runs on its agent's default model; picking one comes with the launcher")

func (h *Harness) Model(context.Context, harness.SessionID, string, string) (string, error) {
	return "", errModelLater
}

func deref(n *int) int {
	if n == nil {
		return 0
	}
	return *n
}
