package streamjson

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"maps"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/google/uuid"
	"golang.org/x/mod/semver"

	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/approval"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

const (
	priorityLater        = "later"
	priorityNext         = "next"
	interruptRef         = "interrupt"
	attnAuthor           = "attn"
	resumeTargetNotFound = "resume_target_not_found"
	switchRef            = "switch"
	modeRef              = "mode"
	effortSetting        = "effortLevel"
)

type mapper struct {
	h *Harness
	c *chat.Chat

	agent   chat.Agent
	cached  *saved
	journal string
	coreRev uint64
	tail    chat.Tail
	turn    chat.Turn
}

func (m *mapper) Step(st *chat.Step) error {
	m.agent = st.Agent
	ctx := m.h.host.Life().Context()
	if err := m.sync(ctx, st.Head.Position); err != nil {
		return err
	}
	raw, err := m.c.Log().State(ctx)
	if err != nil {
		return err
	}
	s, err := m.state(raw, st.Head.Journal.Host)
	if err != nil {
		m.lost(st, err)
		return nil
	}
	m.syncTurn(s)
	fx := &effects{m: m, st: st, s: s, stored: st.Stored}
	for _, got := range st.Got {
		fx.got = got
		switch {
		case got.Exited != nil:
			fx.exited(*got.Exited)
		case got.Unterminated:
		default:
			fx.feed(claudesdk.Line{At: got.At * int64(time.Millisecond), Text: got.Line})
		}
	}
	fx.got = chat.Received{}
	if fx.exit != nil {
		approval.Drop(st, port{fx})
	} else {
		approval.Answer(st, port{fx})
		fx.drain()
	}
	if fx.err != nil {
		return fx.err
	}
	if due := fx.s.Core.Due(); due != 0 && due <= m.now() {
		fx.feed(claudesdk.Tick{At: m.now()})
	}
	if fx.exit == nil {
		if err := m.pump(ctx, fx); err != nil {
			return err
		}
		st.Idle(fx.s.Core.Ready() && !fx.refused && !m.turn.Open && len(fx.stored) == 0 && len(fx.s.Core.Tasks()) == 0)
	}
	st.SetBackground(fx.inBackground())
	m.turn.ReportActivity(st, m.turn.Open, fx.exit != nil, fx.quietCompact, fx.stored)
	st.Compacting(m.tail.Compaction())
	st.Wake(wakeAt(fx.s.Core.Due()))
	if fx.dirty || fx.s.Core.Rev() != m.coreRev {
		encoded, err := fx.s.encode()
		if err != nil {
			return err
		}
		st.SetState(encoded)
		m.coreRev = fx.s.Core.Rev()
	}
	m.cached = &fx.s
	return nil
}

func (m *mapper) syncTurn(s saved) {
	if !m.turn.Open && (s.Core.RunOpen() || s.Compact != "") {
		m.turn.Reopen()
		m.turn.Compact = s.Compact
		m.turn.CompactInput = s.CompactInput
	} else if m.turn.Open && s.Compact != "" {
		m.turn.Compact = s.Compact
		m.turn.CompactInput = s.CompactInput
	}
	if m.turn.Open && s.Interrupted {
		m.turn.Cancelled = true
		m.turn.Stopped = true
	}
}

func (m *mapper) state(raw []byte, journal string) (saved, error) {
	if m.cached != nil && m.journal == journal {
		return *m.cached, nil
	}
	s, err := decodeSaved(raw)
	if err != nil {
		return saved{}, err
	}
	m.cached, m.journal, m.coreRev = &s, journal, s.Core.Rev()
	return s, nil
}

func (m *mapper) lost(st *chat.Step, err error) {
	m.logf("its state cannot drive the agent, so the agent ends: %v", err)
	for _, got := range st.Got {
		if got.Exited != nil && m.turn.Open {
			m.end(st, chat.EndID(m.agent.ID, got), chatlog.End{Outcome: chatlog.CutShort, Calls: m.tail.Unreturned(m.agent.ID)}, got.At, false)
		}
	}
	st.SetBackground(nil)
	if !st.Ending() {
		st.Stop()
	}
}

func wakeAt(due int64) int64 {
	if due == 0 {
		return 0
	}
	return (due + int64(time.Millisecond) - 1) / int64(time.Millisecond)
}

func (m *mapper) now() int64 { return m.h.host.Clock().Now().UnixNano() }

func (m *mapper) nowMS() int64 { return m.h.host.Clock().Now().UnixMilli() }

func (m *mapper) logf(format string, args ...any) {
	m.h.host.Logf("%s: chat %s: "+format, append([]any{m.h.def.ID(), m.c.ID()}, args...)...)
}

func leavingBypassToAModeThatAsksFirst(from, to claudesdk.PermissionMode) []claudesdk.PermissionMode {
	if from == claudesdk.PermissionModeBypassPermissions && to != claudesdk.PermissionModeAcceptEdits {
		return []claudesdk.PermissionMode{claudesdk.PermissionModeAcceptEdits, to}
	}
	return []claudesdk.PermissionMode{to}
}

func (m *mapper) pump(ctx context.Context, fx *effects) error {
	if !fx.s.Core.Ready() || fx.refused {
		return nil
	}
	from := claudesdk.PermissionMode(fx.st.Applied.AgentMode)
	if err := fx.st.SyncPermissionMode(func(agentMode string) error {
		for _, mode := range leavingBypassToAModeThatAsksFirst(from, claudesdk.PermissionMode(agentMode)) {
			ref := modeRef + "/" + strconv.FormatInt(fx.st.Head.Position, 10) + "/" + string(mode)
			fx.feed(claudesdk.Call{At: m.now(), Ref: ref, Request: claudesdk.SetPermissionModeRequest{Mode: mode}})
		}
		return fx.err
	}); err != nil {
		return err
	}
	err := m.turn.Pump(ctx, fx.st, &fx.stored, chat.PumpOptions{
		Ready:            true,
		ActiveTurn:       m.turn.Open,
		CanSendWhileOpen: fx.s.Replied && len(fx.s.Core.Tasks()) > 0,
		Steers:           m.turn.Compact == "",
		Steer: func(in chatlog.Input, parts []chatlog.Input) error {
			pictures, err := imageBlocks(m.c.Log(), in.Pictures)
			if err != nil {
				return err
			}
			priority := priorityNext
			if in.Turn != harness.Steer {
				priority = priorityLater
			}
			id := steerUUID(in.ID, fx.st.Head.Position)
			line, err := userLine(in.Text, pictures, in.Author.ID == attnAuthor, priority, id)
			if err != nil {
				return err
			}
			fx.feed(claudesdk.Send{At: m.now(), Message: claudesdk.UserMessage{Raw: line}})
			fx.s.Steering, fx.dirty = slices.Clone(fx.s.Steering), true
			for _, part := range parts {
				fx.s.Steering = append(fx.s.Steering, steering{Input: part.ID, UUID: id})
			}
			return fx.err
		},
		Unanswered: fx.s.steeringInputs(),
		CancelHolds: func() {
			approval.Cancel(fx.st, port{fx})
			fx.drain()
		},
		SendCancel: func() (bool, error) {
			if fx.err != nil {
				return false, fx.err
			}
			if !fx.s.Core.RunOpen() || fx.s.Interrupted {
				return fx.s.Interrupted, nil
			}
			fx.feed(claudesdk.Call{At: m.now(), Ref: interruptRef + "/" + strconv.FormatInt(fx.st.Head.Position, 10), Request: claudesdk.InterruptRequest{CancelQueued: true}})
			fx.s.Interrupted, fx.dirty = true, true
			return true, fx.err
		},
		Reconcile: func(drift chat.Drift, _, _ bool) (chat.ReconcilePlan, error) {
			return fx.reconcile(drift, m.turn.Open)
		},
		Send: func(in chatlog.Input, _ chat.ReconcilePlan, preface string) error {
			var text string
			var composed bool
			if in.Compact != "" {
				text = chat.CompactCommand
			} else {
				text, composed = in.Text, in.Author.ID == attnAuthor
				if preface != "" {
					text, composed = preface+"\n\n"+text, true
				}
			}
			pictures, err := imageBlocks(m.c.Log(), in.Pictures)
			if err != nil {
				return err
			}
			line, err := userLine(text, pictures, composed, "", "")
			if err != nil {
				return err
			}
			fx.feed(claudesdk.Send{At: m.now(), Message: claudesdk.UserMessage{Raw: line}})
			return fx.err
		},
		AfterSend: func(in chatlog.Input) {
			compactInput := ""
			if in.Compact != "" {
				compactInput = in.ID
			}
			fx.s.Sent, fx.s.SentInput, fx.s.Replied, fx.s.Compact, fx.s.CompactInput, fx.dirty = fx.sent, in.ID, false, in.Compact, compactInput, true
		},
	})
	if err != nil {
		return err
	}
	return fx.err
}

type userMessage struct {
	Type            string      `json:"type"`
	Message         userContent `json:"message"`
	ParentToolUseID *string     `json:"parent_tool_use_id"`
	UUID            string      `json:"uuid,omitempty"`
	Priority        string      `json:"priority,omitempty"`
	ClientComposed  bool        `json:"client_composed,omitempty"`
}

type userContent struct {
	Role    string `json:"role"`
	Content any    `json:"content"`
}

type textBlock struct {
	Type string `json:"type"`
	Text string `json:"text"`
}

type imageBlock struct {
	Type   string      `json:"type"`
	Source imageSource `json:"source"`
}

type imageSource struct {
	Type      string `json:"type"`
	MediaType string `json:"media_type"`
	Data      string `json:"data"`
}

func imageBlocks(log *chatlog.Chat, pictures []protocol.ChatPicture) ([]any, error) {
	var blocks []any
	for _, picture := range pictures {
		data, err := log.ReadPicture(picture.ID)
		if err != nil {
			return nil, err
		}
		blocks = append(blocks, imageBlock{Type: "image", Source: imageSource{Type: "base64", MediaType: picture.MediaType, Data: data}})
	}
	return blocks, nil
}

func userLine(text string, pictures []any, composed bool, priority, id string) ([]byte, error) {
	content := any(text)
	if len(pictures) > 0 {
		if text != "" {
			pictures = append([]any{textBlock{Type: "text", Text: text}}, pictures...)
		}
		content = pictures
	}
	return json.Marshal(userMessage{Type: "user", Message: userContent{Role: "user", Content: content}, UUID: id, Priority: priority, ClientComposed: composed})
}

func steerUUID(input string, position int64) string {
	return uuid.NewSHA1(uuid.NameSpaceOID, []byte(input+"/"+strconv.FormatInt(position, 10))).String()
}

func (m *mapper) end(st *chat.Step, id string, end chatlog.End, at int64, quiet bool) {
	if end.Model == "" {
		end.Model = configOf(st.Head.AgentConfig).Model
	}
	m.turn.Finish(st, id, end, at, m.h.def.ID(), quiet)
	m.tail.ForgetReturned()
}

func (m *mapper) Working(ctx context.Context) (bool, error) {
	if err := m.sync(ctx, 0); err != nil {
		return false, err
	}
	if m.turn.Open {
		return true, nil
	}
	raw, err := m.c.Log().State(ctx)
	if err != nil || len(raw) == 0 {
		return false, err
	}
	s, err := decodeSaved(raw)
	return err == nil && (s.Core.RunOpen() || s.Compact != ""), nil
}

func (m *mapper) Steers(ctx context.Context) (bool, error) { return m.Working(ctx) }

func (m *mapper) Offered(agentConfig string) (string, []string) {
	c := configOf(agentConfig)
	return c.Model, c.Models
}

func (m *mapper) ResolveModel(agentConfig, id string) string {
	return cmp.Or(configOf(agentConfig).Aliases[id], id)
}

func (m *mapper) sync(ctx context.Context, position int64) error {
	return m.tail.Sync(ctx, m.c, m.agent.ID, position, &m.turn, chat.TailOptions{TrackAllCalls: true})
}

type config struct {
	Model   string            `json:"model,omitempty"`
	Models  []string          `json:"models,omitempty"`
	Aliases map[string]string `json:"aliases,omitempty"`
}

func configOf(raw string) config {
	var c config
	_ = json.Unmarshal([]byte(raw), &c)
	return c
}

type effects struct {
	m            *mapper
	st           *chat.Step
	s            saved
	stored       []chatlog.Input
	got          chat.Received
	exit         *chat.Exit
	answers      []claudesdk.Answer
	sent         int64
	dirty        bool
	refused      bool
	settled      bool
	quietCompact bool
	err          error
}

func (fx *effects) fail(err error) {
	if fx.err == nil {
		fx.err = err
	}
}

func (fx *effects) feed(ev claudesdk.Event) {
	fx.s.Core = claudesdk.Step(fx.s.Core, ev, fx)
	fx.drain()
}

func (fx *effects) drain() {
	for len(fx.answers) > 0 {
		next := fx.answers[0]
		fx.answers = fx.answers[1:]
		fx.s.Core = claudesdk.Step(fx.s.Core, next, fx)
	}
}

func (fx *effects) at() int64 {
	if fx.got.At != 0 {
		return fx.got.At
	}
	return fx.m.nowMS()
}

func (fx *effects) id() string {
	if fx.got.Exited == nil && fx.got.End == 0 {
		return "end/" + fx.m.agent.ID + "/after/" + strconv.FormatInt(fx.st.Head.Journal.Offset, 10)
	}
	return chat.EndID(fx.m.agent.ID, fx.got)
}

func (fx *effects) exited(exit chat.Exit) {
	fx.exit = &exit
	ev := claudesdk.Exited{At: fx.got.At * int64(time.Millisecond), Stderr: exit.Stderr}
	if exit.HostGone {
		ev.Signal = "harness host gone"
	} else {
		ev.Code = claudesdk.Value(exit.Code)
	}
	fx.feed(ev)
	fx.closeCompaction()
	if fx.s.CompactInput != "" {
		fx.st.Compacted(fx.s.CompactInput, "agent exited during compaction")
		fx.s.CompactInput, fx.dirty = "", true
	}
	quiet := fx.s.Compact == chatlog.CompactIdle
	fx.s.Compact = ""
	if quiet {
		fx.quietCompact = true
	}
	if fx.m.turn.Open {
		fx.m.end(fx.st, fx.id(), fx.exitEnd(), fx.at(), quiet)
	}
	if exit.Stderr != "" {
		fx.m.logf("agent %s exited %d: %s", fx.m.agent.ID, exit.Code, exit.Stderr)
	} else if exit.HostGone {
		fx.m.logf("agent %s exited: harness host gone", fx.m.agent.ID)
	}
}

func (fx *effects) exitEnd() chatlog.End {
	if fx.exit != nil && fx.s.Sent > fx.exit.Read {
		if fx.s.SentInput != "" {
			fx.st.Input(chatlog.MarkUnsent{ID: fx.s.SentInput})
		}
		return chatlog.End{Outcome: chatlog.Failed, StopReason: chat.StopUnsent, Message: "Claude Code ended before it read these words"}
	}
	return chatlog.End{Outcome: chatlog.CutShort, Calls: fx.m.tail.Unreturned(fx.m.agent.ID)}
}

func (fx *effects) Write(w claudesdk.Write) { fx.sent = fx.st.Send(w.Line) }

func (fx *effects) Yield(y claudesdk.Yield) {
	m := y.Message
	if m.Kind() == "system/init" {
		fx.systemInit(m.Raw)
		return
	}
	if l, ok := m.CommandLifecycle(); ok {
		fx.steered(l)
		return
	}
	if fx.task(m) || fx.notice(m) || fx.rateLimit(m) {
		return
	}
	if p, ok := m.PartialAssistant(); ok {
		fx.streamed(p)
		return
	}
	if a, ok := m.Assistant(); ok {
		fx.limitedReply(a)
		fx.assistant(a)
		return
	}
	if u, ok := m.User(); ok {
		fx.toolResults(u)
		fx.replayed(u)
		return
	}
	if out, ok := m.LocalCommandOutput(); ok {
		fx.localCommand(out)
		return
	}
	if m.Type == "result" {
		fx.s.Replied, fx.dirty = true, true
	}
}

func (fx *effects) steered(l claudesdk.CommandLifecycle) {
	carried := func(s steering) bool { return s.UUID == l.CommandUUID }
	first := slices.IndexFunc(fx.s.Steering, carried)
	if first < 0 || l.State == claudesdk.CommandQueued {
		return
	}
	prompt, sent := fx.s.Steering[first].Input, fx.s.Steering
	fx.s.Steering, fx.dirty = slices.DeleteFunc(slices.Clone(sent), carried), true
	if l.State == claudesdk.CommandCancelled {
		return
	}
	for _, s := range sent[first:] {
		waits := slices.IndexFunc(fx.stored, func(in chatlog.Input) bool { return in.ID == s.Input })
		if carried(s) && waits >= 0 {
			fx.m.turn.Take(fx.st, &fx.stored, fx.stored[waits], prompt, nil, fx.at())
			fx.s.Replied = false
		}
	}
}

func (fx *effects) systemInit(raw json.RawMessage) {
	var init struct {
		SessionID string  `json:"session_id"`
		Model     string  `json:"model"`
		Effort    *string `json:"effort"`
	}
	_ = json.Unmarshal(raw, &init)
	if init.SessionID != "" && init.SessionID != fx.st.Head.AgentSession {
		fx.st.SetAgentSession(init.SessionID)
	}
	fx.setConfig(func(c *config) { c.Model = init.Model })
	fx.initModel(init.Model, init.Effort)
}

func (fx *effects) setConfig(change func(*config)) {
	c := configOf(fx.st.Head.AgentConfig)
	before := c
	change(&c)
	if c.Model == before.Model && slices.Equal(c.Models, before.Models) && maps.Equal(c.Aliases, before.Aliases) {
		return
	}
	raw, err := json.Marshal(c)
	if err == nil {
		fx.st.SetAgentConfig(string(raw))
		fx.st.Head.AgentConfig = string(raw)
	}
}

func (fx *effects) Ask(a claudesdk.Ask) {
	ask, ok := a.Request.(claudesdk.CanUseToolRequest)
	if !ok {
		fx.answers = append(fx.answers, claudesdk.Answer{ID: a.ID, Err: "attn answers no " + a.Request.Subtype()})
		return
	}
	request, err := json.Marshal(heldAsk{ID: a.ID, Input: ask.ToolInput})
	if err != nil {
		fx.answers = append(fx.answers, claudesdk.Answer{ID: a.ID, Err: err.Error()})
		return
	}
	call, asked := fx.heldCall(ask)
	reason, _ := ask.Options.DecisionReason.Get()
	approval.Ask(fx.st, fx.m.h.host, fx.m.c.ID(), call, lastingSubject(asked), reason, request, port{fx})
}

func lastingSubject(c chatlog.Call) *approvaljudge.Call {
	switch c.Tool {
	case chatlog.ToolExecute:
		return approval.Shell(c.Input, "command")
	case chatlog.ToolFetch:
		return approval.Fetch(c.Input)
	}
	return approval.Tool(c.Name)
}

type heldAsk struct {
	ID    string          `json:"id"`
	Input json.RawMessage `json:"input,omitempty"`
}

func (fx *effects) heldCall(ask claudesdk.CanUseToolRequest) (string, chatlog.Call) {
	toolUse := ask.Options.ToolUseID
	call, known := fx.call(toolUse)
	if !known {
		fx.callInput(toolUse, ask.ToolName, ask.ToolInput, "")
		call, _ = fx.call(toolUse)
	}
	return chat.CallID(fx.m.agent.ID, toolUse), call
}

func (fx *effects) Cancel(c claudesdk.Cancel) {
	for _, h := range fx.st.Holds() {
		var ask heldAsk
		if json.Unmarshal(h.Request, &ask) == nil && ask.ID == c.ID {
			approval.Withdraw(fx.st, h.Call, port{fx})
		}
	}
}

type port struct{ fx *effects }

func (p port) Answer(request json.RawMessage, d approval.Decision) {
	var ask heldAsk
	if err := json.Unmarshal(request, &ask); err != nil {
		p.fx.fail(err)
		return
	}
	result := claudesdk.PermissionResult{Behavior: claudesdk.PermissionAllow, UpdatedInput: ask.Input}
	switch d := d.(type) {
	case approval.Refusal:
		result = claudesdk.PermissionResult{Behavior: claudesdk.PermissionDeny, Message: claudesdk.Value(d.Text)}
	case approval.Cancelled:
		result = claudesdk.PermissionResult{Behavior: claudesdk.PermissionDeny, Message: claudesdk.Value(d.Text), Interrupt: claudesdk.Value(true)}
	}
	raw, err := json.Marshal(result)
	if err != nil {
		p.fx.answers = append(p.fx.answers, claudesdk.Answer{ID: ask.ID, Err: err.Error()})
		return
	}
	p.fx.answers = append(p.fx.answers, claudesdk.Answer{ID: ask.ID, Result: raw})
}

func (p port) Show(id string, a chatlog.Approval) {
	call, found, err := p.fx.m.tail.Call(p.fx.m.h.host.Life().Context(), p.fx.m.c, id)
	if err != nil {
		p.fx.fail(err)
		return
	}
	if !found {
		return
	}
	call.Approval = &a
	p.fx.st.Change(chatlog.Set{ID: id, Data: call})
	p.fx.m.tail.PutCall(id, call)
}

func (fx *effects) Resolve(r claudesdk.Resolve) {
	switch {
	case r.Ref == switchRef:
		fx.switched(r.Err)
	case claudesdk.Unanswered(r.Err):
	case r.Ref == claudesdk.InitializeRef && r.Err != nil:
		fx.refuse(r.Err)
	case r.Ref == claudesdk.InitializeRef:
		fx.initialized(r.Value)
	case strings.HasPrefix(r.Ref, modeRef+"/") && r.Err != nil:
		fx.st.PermissionModeRefused(fx.m.agent.ID+"/"+r.Ref, fx.at(), r.Err.Error())
	case r.Err != nil:
		fx.m.logf("Claude Code refused %s: %v", r.Ref, r.Err)
	}
}

func (fx *effects) reconcile(drift chat.Drift, runOpen bool) (chat.ReconcilePlan, error) {
	if fx.s.Switching != nil {
		return chat.ReconcilePlan{Action: chat.Converging}, nil
	}
	if !runOpen && len(fx.s.Core.Tasks()) == 0 && (drift.Instructions || drift.Tools) {
		return chat.ReconcilePlan{Action: chat.RestartWhenIdle}, nil
	}
	now := fx.running()
	switch {
	case drift.Model:
		next := model{ID: fx.st.Desired.Model}
		fx.s.Switching, fx.dirty = &next, true
		fx.feed(claudesdk.Call{At: fx.m.now(), Ref: switchRef, Request: claudesdk.SetModelRequest{Model: claudesdk.Value(fx.st.Desired.Model)}})
		return chat.ReconcilePlan{Action: chat.Converging}, nil
	case drift.Effort:
		settings, _ := json.Marshal(map[string]string{effortSetting: fx.st.Desired.Effort})
		next := model{ID: now.ID, Effort: fx.st.Desired.Effort}
		fx.s.Switching, fx.dirty = &next, true
		fx.feed(claudesdk.Call{At: fx.m.now(), Ref: switchRef, Request: claudesdk.ApplyFlagSettingsRequest{Settings: settings}})
		return chat.ReconcilePlan{Action: chat.Converging}, nil
	case !fx.settled && fx.st.Desired.Model == "" && now.ID != "":
		fx.settleModel(now.ID, cmp.Or(fx.st.Desired.Effort, now.Effort), "")
	}
	return chat.ReconcilePlan{Action: chat.Converged}, nil
}

func (fx *effects) switched(err error) {
	asked := fx.s.Switching
	fx.s.Switching, fx.dirty = nil, true
	switch {
	case claudesdk.Unanswered(err):
	case err == nil:
		fx.s.Model = *asked
		applied := fx.st.Applied
		applied.Model, applied.Effort = asked.ID, asked.Effort
		fx.st.SetApplied(applied)
	default:
		fx.m.logf("Claude Code refused to switch to %+v: %v", *asked, err)
		now := fx.running()
		fx.settleModel(now.ID, now.Effort, "could not switch the model: "+err.Error())
	}
}

func (fx *effects) running() model {
	now := model{ID: fx.st.Applied.Model, Effort: fx.st.Applied.Effort}
	if now.ID == "" {
		now = fx.s.Model
	}
	if now.ID == "" {
		now.ID = configOf(fx.st.Head.AgentConfig).Model
	}
	return now
}

func (fx *effects) settleModel(id, effort, text string) {
	fx.settled = true
	var notice *chatlog.Add
	if text != "" {
		noticeID := "model/" + fx.m.agent.ID + "/after/" + strconv.FormatInt(fx.m.tail.Last(), 10)
		if fx.got.End != 0 {
			noticeID = "model/" + fx.m.agent.ID + "/" + strconv.FormatInt(fx.got.End, 10)
		}
		now := chatlog.Model{Harness: string(fx.m.h.def.ID()), ID: id, Effort: effort}
		notice = &chatlog.Add{ID: noticeID, Data: chatlog.Notice{Event: chatlog.NoticeModel, Text: text, Model: &now, At: fx.at()}}
	}
	fx.st.SettleModel(fx.m.h.def.ID(), id, effort, notice)
	pausepoint.At(pausepoint.StreamJSONModelNoted)
}

func (fx *effects) initialized(answer json.RawMessage) {
	var init struct {
		Version string `json:"claude_code_version"`
		Models  []struct {
			Value    string `json:"value"`
			Resolved string `json:"resolvedModel"`
		} `json:"models"`
		Commands []wireSlashCommand `json:"commands"`
	}
	_ = json.Unmarshal(answer, &init)
	if found := "v" + init.Version; semver.IsValid(found) && semver.Compare(found, "v"+claudesdk.Floor) < 0 {
		fx.refuse(&claudesdk.TooOldError{Found: init.Version, Floor: claudesdk.Floor})
		return
	}
	var models []string
	var aliases map[string]string
	for _, model := range init.Models {
		models = append(models, model.Value)
		if model.Resolved != "" && model.Resolved != model.Value {
			if aliases == nil {
				aliases = map[string]string{}
			}
			aliases[model.Value] = model.Resolved
		}
	}
	fx.setConfig(func(c *config) { c.Models, c.Aliases = models, aliases })
	if init.Commands != nil {
		fx.setCommands(init.Commands)
	}
}

func (fx *effects) refuse(err error) {
	if fx.refused {
		return
	}
	fx.m.logf("the agent cannot run this chat: %v", err)
	fx.refused = true
	message := "attn could not start the agent: " + err.Error()
	inputs, entries := chat.Unsent(fx.stored, message, fx.at())
	fx.st.Input(inputs...)
	fx.st.Change(entries...)
	fx.st.RefuseStart(message)
	for _, in := range fx.stored {
		if in.Compact != "" {
			fx.st.Compacted(in.ID, message)
		}
	}
	fx.stored = nil
	if fx.exit == nil && !fx.st.Ending() {
		fx.st.Stop()
	}
}

func (fx *effects) RunOpened(claudesdk.RunOpened) {
	if fx.s.Core.Ready() && !fx.m.turn.Open {
		fx.m.turn.BeginOwn(fx.s.Compact == chatlog.CompactIdle)
	}
}

func (fx *effects) RunEnded(e claudesdk.RunEnded) {
	lastCall, held := fx.s.Tokens, fx.s.Limit
	compactInput := fx.s.CompactInput
	quiet := fx.s.Compact == chatlog.CompactIdle
	if quiet {
		fx.quietCompact = true
	}
	if !fx.m.turn.Open {
		fx.s.Sent, fx.s.SentInput, fx.s.Replied, fx.s.Interrupted, fx.s.Compact, fx.s.CompactInput, fx.s.Tokens, fx.s.Limit, fx.dirty = 0, "", false, false, "", "", tokens{}, nil, true
		fx.closeCompaction()
		if compactInput != "" {
			fx.st.Compacted(compactInput, "compaction did not run")
		}
		return
	}
	var end chatlog.End
	switch {
	case e.By == claudesdk.RunEndExit:
		end = fx.exitEnd()
	case e.Result != nil:
		end = fx.resultEnd(e.Result.Raw, lastCall)
		held.reason(&end)
	default:
		end = chatlog.End{Outcome: chatlog.Failed, StopReason: string(e.By), Message: "Claude Code ended the run without a result"}
	}
	fx.s.Sent, fx.s.SentInput, fx.s.Replied, fx.s.Interrupted, fx.s.Compact, fx.s.CompactInput, fx.s.Tokens, fx.s.Limit, fx.dirty = 0, "", false, false, "", "", tokens{}, nil, true
	fx.closeCompaction()
	if compactInput != "" {
		failed := ""
		comp := fx.m.tail.Compaction()
		switch {
		case comp != nil && comp.Event() == chatlog.NoticeCompactionFailed:
			failed = cmp.Or(comp.Of().Message, "compaction failed")
		case end.Outcome != chatlog.Answered:
			failed = cmp.Or(end.Message, "compaction failed")
		}
		fx.st.Compacted(compactInput, failed)
	}
	fx.m.end(fx.st, fx.id(), end, fx.at(), quiet)
}

func (fx *effects) CloseInput() {}

func (fx *effects) Refused(r claudesdk.Refused) {
	fx.m.logf("the contract core refused a step: %v", r.Err)
}

func (fx *effects) Ended(e claudesdk.Ended) {
	var exit *claudesdk.ExitError
	switch {
	case errors.As(e.Err, &exit) && exit.StartupFailureReason == resumeTargetNotFound:
		fx.lostSession()
	case fx.exit != nil && (fx.st.Ending() || fx.st.Switching()):
	case fx.exit != nil && fx.exit.HostGone && len(fx.stored) == 0:
	case e.Err != nil && (fx.exit == nil || !fx.s.Core.Ready()):
		fx.refuse(e.Err)
	case fx.exit != nil && !fx.s.Core.Ready() && len(fx.stored) > 0:
		fx.refuse(errors.New("exited before initializing"))
	}
}

func (fx *effects) lostSession() {
	at := fx.at()
	message := "Claude Code had no conversation to resume"
	inputs, entries := chat.Unsent(fx.stored, message, at)
	fx.st.Input(inputs...)
	fx.st.Change(entries...)
	for _, in := range fx.stored {
		if in.Compact != "" {
			fx.st.Compacted(in.ID, message)
		}
	}
	fx.st.Change(chatlog.Add{ID: "reset/" + fx.m.agent.ID, Data: chatlog.Notice{Event: chatlog.NoticeReset, Text: "Claude Code could not resume its conversation, so the next prompt starts a new one", At: at}})
	fx.st.ForgetAgentSession()
	fx.refused, fx.stored = true, nil
}
