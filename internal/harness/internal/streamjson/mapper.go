package streamjson

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"maps"
	"slices"
	"strconv"
	"time"

	"golang.org/x/mod/semver"

	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/approval"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/pausepoint"
)

const (
	priorityLater        = "later"
	interruptRef         = "interrupt"
	attnAuthor           = "attn"
	resumeTargetNotFound = "resume_target_not_found"
	switchRef            = "switch"
	effortSetting        = "effortLevel"
)

type mapper struct {
	h *Harness
	c *chat.Chat

	agent   chat.Agent
	cached  *saved
	journal string
	coreRev uint64
	view    view
	turned  bool
}

type view struct {
	loaded       bool
	seen         int64
	last         int64
	open         bool
	stopped      bool
	compactAsked bool
	calls        map[string]chatlog.Call
	compaction   *chat.Compaction
	commands     []chatlog.SlashCommand
}

func (m *mapper) Step(st *chat.Step) error {
	m.agent = st.Agent
	ctx := m.h.host.Life().Context()
	stored, err := m.c.Log().Stored(ctx)
	if err != nil {
		return err
	}
	if err := m.sync(ctx); err != nil {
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
	m.view.open = m.view.open || s.Core.RunOpen() || s.Compact != ""
	fx := &effects{m: m, st: st, s: s, stored: stored}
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
		st.Idle(fx.s.Core.Ready() && !fx.refused && !m.view.open && len(fx.stored) == 0 && len(fx.s.Core.Tasks()) == 0)
	}
	idleCompact := fx.s.Compact == chatlog.CompactIdle || fx.quietCompact || onlyIdleCompact(fx.stored)
	working := (m.view.open && fx.s.Compact != chatlog.CompactIdle) || hasWork(fx.stored)
	if working || m.turned || !idleCompact {
		st.Report(chat.Activity{Working: working, Turned: m.turned})
	}
	st.Compacting(m.view.compaction)
	m.turned = false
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
		if got.Exited != nil && m.view.open {
			m.end(st, m.endID(got), chatlog.End{Outcome: chatlog.CutShort, Calls: m.unreturned()}, got.At, false)
		}
	}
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

func (m *mapper) pump(ctx context.Context, fx *effects) error {
	st, stored := fx.st, fx.stored
	if !fx.s.Core.Ready() || fx.refused {
		return nil
	}
	if m.view.open {
		if in := chat.FirstInterrupt(stored); in != nil && !m.view.stopped {
			st.Change(chatlog.Add{ID: "stop/" + in.ID, Data: chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: &in.Author, At: m.nowMS()}})
			m.view.stopped = true
		}
		if (st.Stopping() || m.view.stopped) && fx.s.Core.RunOpen() && !fx.s.Interrupted {
			fx.feed(claudesdk.Call{At: m.now(), Ref: interruptRef + "/" + strconv.FormatInt(st.Head.Position, 10), Request: claudesdk.InterruptRequest{}})
			fx.s.Interrupted, fx.dirty = true, true
		}
		if m.view.stopped || !fx.s.Replied || len(fx.s.Core.Tasks()) == 0 {
			return nil
		}
	}
	hasInput := len(stored) > 0
	var in chatlog.Input
	if hasInput {
		in = stored[0]
		if interrupt := chat.FirstInterrupt(stored); interrupt != nil {
			in = *interrupt
		}
	}
	plan, err := st.Reconcile(hasInput, hasInput && in.Compact != "", func(drift chat.Drift) (chat.ReconcilePlan, error) {
		return fx.reconcile(drift, m.view.open)
	})
	if err != nil {
		return err
	}
	if plan.Action != chat.Converged || !hasInput {
		return nil
	}
	if m.view.open && in.Compact != "" {
		return nil
	}
	priority := ""
	if m.view.open {
		priority = priorityLater
	}
	var text string
	var composed bool
	if in.Compact != "" {
		text = chat.CompactCommand
	} else {
		text, composed = in.Text, in.Author.ID == attnAuthor
		if owed := st.Head.Owed; owed != nil {
			_, offered := m.h.host.ChatTools(m.c.ID())
			told, err := chat.CatchUp(ctx, m.c.Log(), *owed, offered)
			if err != nil {
				return err
			}
			if told != "" {
				text, composed = told+"\n\n"+text, true
			}
			st.SetCaughtUp()
		}
	}
	line, err := userLine(text, composed, priority)
	if err != nil {
		return err
	}
	st.Input(chatlog.Move{ID: in.ID, To: chatlog.InputSent})
	m.open(st, in)
	fx.feed(claudesdk.Send{At: m.now(), Message: claudesdk.UserMessage{Raw: line}})
	compactInput := ""
	if in.Compact != "" {
		compactInput = in.ID
	}
	fx.s.Sent, fx.s.Replied, fx.s.Compact, fx.s.CompactInput, fx.dirty = fx.sent, false, in.Compact, compactInput, true
	fx.stored = slices.DeleteFunc(slices.Clone(stored), func(s chatlog.Input) bool { return s.ID == in.ID })
	if in.Compact == "" {
		m.h.host.Events().Prompt(harness.FromSession(m.c.ID()), m.h.host.Clock().Now(), harness.Prompt{Text: in.Text, Live: true, Titles: true})
	}
	return nil
}

type userMessage struct {
	Type            string      `json:"type"`
	Message         userContent `json:"message"`
	ParentToolUseID *string     `json:"parent_tool_use_id"`
	Priority        string      `json:"priority,omitempty"`
	ClientComposed  bool        `json:"client_composed,omitempty"`
}

type userContent struct {
	Role    string `json:"role"`
	Content string `json:"content"`
}

func userLine(text string, composed bool, priority string) ([]byte, error) {
	return json.Marshal(userMessage{Type: "user", Message: userContent{Role: "user", Content: text}, Priority: priority, ClientComposed: composed})
}

func hasWork(stored []chatlog.Input) bool {
	for _, in := range stored {
		if in.Compact != chatlog.CompactIdle {
			return true
		}
	}
	return false
}

func onlyIdleCompact(stored []chatlog.Input) bool { return len(stored) > 0 && !hasWork(stored) }

func (m *mapper) open(st *chat.Step, in chatlog.Input) {
	if in.Compact == "" {
		st.Change(chatlog.Add{ID: "u/" + in.ID, Data: chatlog.User{Input: in.ID, Author: in.Author, Text: in.Text, At: m.nowMS()}})
	}
	if !m.view.open {
		m.view.open, m.view.stopped = true, false
	}
	m.view.compactAsked = in.Compact != "" || chat.IsCompactCommand(in.Text)
	if in.Compact != chatlog.CompactIdle {
		m.turned = true
	}
}

func (m *mapper) end(st *chat.Step, id string, end chatlog.End, at int64, quiet bool) {
	end.At, end.Harness = at, string(m.h.def.ID())
	if end.Model == "" {
		end.Model = configOf(st.Head.AgentConfig).Model
	}
	st.Change(chatlog.Add{ID: id, Data: end})
	m.view.open, m.view.stopped = false, false
	if !quiet {
		m.turned = true
	}
	m.forgetReturned()
}

func (m *mapper) endID(got chat.Received) string {
	if got.Exited != nil {
		return "end/" + m.agent.ID + "/exit"
	}
	return "end/" + m.agent.ID + "/" + strconv.FormatInt(got.End, 10)
}

func (m *mapper) Working(ctx context.Context) (bool, error) {
	if err := m.sync(ctx); err != nil {
		return false, err
	}
	if m.view.open {
		return true, nil
	}
	raw, err := m.c.Log().State(ctx)
	if err != nil || len(raw) == 0 {
		return false, err
	}
	s, err := decodeSaved(raw)
	return err == nil && (s.Core.RunOpen() || s.Compact != ""), nil
}

func (m *mapper) Offered(agentConfig string) (string, []string) {
	c := configOf(agentConfig)
	return c.Model, c.Models
}

func (m *mapper) ResolveModel(agentConfig, id string) string {
	return cmp.Or(configOf(agentConfig).Aliases[id], id)
}

func (m *mapper) sync(ctx context.Context) error {
	if !m.view.loaded {
		if err := m.load(ctx); err != nil {
			return err
		}
		m.c.ReportUsage(ctx)
		return nil
	}
	read, err := m.c.Log().Changed(ctx, m.view.seen)
	if err != nil {
		return err
	}
	ended, answered := false, false
	for _, e := range read.Entries {
		m.observe(e)
		if end, ok := e.Data.(chatlog.End); ok {
			ended, answered = true, answered || end.Outcome == chatlog.Answered
		}
	}
	m.view.seen = read.Position
	if answered {
		m.h.host.Events().Replied(m.c.ID())
	}
	if ended {
		m.c.ReportUsage(ctx)
	}
	return nil
}

func (m *mapper) load(ctx context.Context) error {
	cmds, err := chat.CommandsOf(ctx, m.c.Log(), string(m.h.def.ID()))
	if err != nil {
		return err
	}
	m.view.commands, m.view.calls = cmds, map[string]chatlog.Call{}
	var since []chatlog.Entry
	before := int64(0)
	for {
		page, err := m.c.Log().Page(ctx, before, chat.PageSize)
		if err != nil {
			return err
		}
		m.view.seen = max(m.view.seen, page.Position)
		for i := len(page.Entries) - 1; i >= 0; i-- {
			e := page.Entries[i]
			since = append(since, e)
			switch e.Data.(type) {
			case chatlog.User, chatlog.End:
				m.replay(since)
				return nil
			}
		}
		if len(page.Entries) < chat.PageSize {
			m.replay(since)
			return nil
		}
		before = page.Entries[0].Seq
	}
}

func (m *mapper) replay(newestFirst []chatlog.Entry) {
	m.view.loaded = true
	for i := len(newestFirst) - 1; i >= 0; i-- {
		m.observe(newestFirst[i])
	}
}

func (m *mapper) observe(e chatlog.Entry) {
	m.observeCall(e)
	if c, ok := chat.RecoverCompaction(m.agent.ID, e); ok {
		m.view.compaction = c
	}
	if e.Seq <= m.view.last {
		return
	}
	m.view.last = e.Seq
	switch d := e.Data.(type) {
	case chatlog.User:
		if !m.view.open {
			m.view.open, m.view.stopped = true, false
		}
		m.view.compactAsked = chat.IsCompactCommand(d.Text)
	case chatlog.End:
		m.view.open, m.view.stopped = false, false
	case chatlog.Notice:
		if m.view.open && d.Event == chatlog.NoticeInterrupted {
			m.view.stopped = true
		}
		if d.Model != nil && d.Model.Harness != "" && d.Model.Harness != string(m.h.def.ID()) {
			m.view.commands = nil
		}
		if d.Event == chatlog.NoticeCommands && d.Commands != nil && (d.Commands.Harness == "" || d.Commands.Harness == string(m.h.def.ID())) {
			m.view.commands = d.Commands.Items
		}
	}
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
	return fx.m.endID(fx.got)
}

func (fx *effects) exited(exit chat.Exit) {
	fx.exit = &exit
	fx.feed(claudesdk.Exited{At: fx.got.At * int64(time.Millisecond), Code: claudesdk.Value(exit.Code), Stderr: exit.Stderr})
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
	if fx.m.view.open {
		fx.m.end(fx.st, fx.id(), fx.exitEnd(), fx.at(), quiet)
	}
	if exit.Stderr != "" {
		fx.m.logf("agent %s exited %d: %s", fx.m.agent.ID, exit.Code, exit.Stderr)
	}
}

func (fx *effects) exitEnd() chatlog.End {
	if fx.s.Sent > fx.exit.Read {
		return chatlog.End{Outcome: chatlog.Failed, StopReason: chat.StopUnsent, Message: "Claude Code ended before it read these words"}
	}
	return chatlog.End{Outcome: chatlog.CutShort, Calls: fx.m.unreturned()}
}

func (fx *effects) Write(w claudesdk.Write) { fx.sent = fx.st.Send(w.Line) }

func (fx *effects) Yield(y claudesdk.Yield) {
	m := y.Message
	if m.Kind() == "system/init" {
		fx.systemInit(m.Raw)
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
	if _, known := fx.call(toolUse); !known {
		fx.callInput(toolUse, ask.ToolName, ask.ToolInput, "")
	}
	id := callID(fx.m.agent.ID, toolUse)
	return id, fx.m.view.calls[id]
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
	call, ok := p.fx.m.view.calls[id]
	if !ok {
		e, found, err := p.fx.m.c.Log().Entry(p.fx.m.h.host.Life().Context(), id)
		if err != nil {
			p.fx.fail(err)
			return
		}
		if call, ok = e.Data.(chatlog.Call); !found || !ok {
			return
		}
	}
	call.Approval = &a
	p.fx.st.Change(chatlog.Set{ID: id, Data: call})
	p.fx.m.view.calls[id] = call
}

func (fx *effects) Resolve(r claudesdk.Resolve) {
	switch {
	case r.Ref == claudesdk.InitializeRef && errors.Is(r.Err, claudesdk.ErrClosed):
	case r.Ref == claudesdk.InitializeRef && r.Err != nil:
		fx.refuse(r.Err)
	case r.Ref == claudesdk.InitializeRef:
		fx.initialized(r.Value)
	case r.Ref == switchRef:
		fx.switched(r.Err)
	case r.Err != nil && !errors.Is(r.Err, claudesdk.ErrClosed):
		fx.m.logf("Claude Code refused %s: %v", r.Ref, r.Err)
	}
}

func (fx *effects) reconcile(drift chat.Drift, runOpen bool) (chat.ReconcilePlan, error) {
	if fx.s.Switching != nil {
		return chat.ReconcilePlan{Action: chat.Converging}, nil
	}
	if !runOpen && (drift.Instructions || drift.Tools) {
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
	case errors.Is(err, claudesdk.ErrClosed):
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
		noticeID := "model/" + fx.m.agent.ID + "/after/" + strconv.FormatInt(fx.m.view.last, 10)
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
	if fx.s.Core.Ready() && !fx.m.view.open {
		fx.m.view.open, fx.m.view.stopped = true, false
		if fx.s.Compact != chatlog.CompactIdle {
			fx.m.turned = true
		}
	}
}

func (fx *effects) RunEnded(e claudesdk.RunEnded) {
	lastCall, held := fx.s.Tokens, fx.s.Limit
	compactInput := fx.s.CompactInput
	quiet := fx.s.Compact == chatlog.CompactIdle
	if quiet {
		fx.quietCompact = true
	}
	fx.s.Sent, fx.s.Replied, fx.s.Interrupted, fx.s.Compact, fx.s.CompactInput, fx.s.Tokens, fx.s.Limit, fx.dirty = 0, false, false, "", "", tokens{}, nil, true
	fx.closeCompaction()
	if !fx.m.view.open {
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
	if compactInput != "" {
		failed := ""
		switch {
		case fx.m.view.compaction != nil && fx.m.view.compaction.Event() == chatlog.NoticeCompactionFailed:
			failed = cmp.Or(fx.m.view.compaction.Of().Message, "compaction failed")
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
	case e.Err != nil && (fx.exit == nil || !fx.s.Core.Ready()):
		fx.refuse(e.Err)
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
