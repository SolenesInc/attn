package attnx

import (
	"cmp"
	"context"
	"encoding/json"
	"fmt"
	"maps"
	"slices"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/approval"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/pausepoint"
)

// maxCut bounds how often in a row attn starts an attnx again that ends in the middle of a run and stores nothing.
// Receipt: attnx itself gives a model call up after 4 starts (RETRIES in attnx-agent/src/generation.rs) and never
// starts a command twice, so only an attnx that cannot work gets this far.
const maxCut = 10

type mapper struct {
	h *Harness
	c *chat.Chat

	journal string
	cached  *saved
	tail    chat.Tail
	turn    chat.Turn
	// compacting holds while no end of a run follows the newest compaction in the log.
	compacting bool
}

func (m *mapper) Step(st *chat.Step) error {
	ctx := m.h.host.Life().Context()
	s, err := m.state(ctx, st.Head.Journal.Host)
	if err != nil {
		return err
	}
	if err := m.sync(ctx, s.Session, st.Head.Position); err != nil {
		return err
	}
	m.turn.Cancelled = m.turn.Open && s.Stopping
	fx := &effects{m: m, st: st, s: s, config: configOf(st.Head.AgentConfig), stored: st.Stored}
	for _, got := range st.Got {
		fx.got = got
		switch {
		case got.Exited != nil:
			fx.exited(*got.Exited)
		case got.Unterminated:
		default:
			fx.line(got.Line)
		}
	}
	fx.got = chat.Received{}
	if fx.exit == nil && s.Session != "" && fx.s.Opened && !fx.s.Refused && !fx.config.StopOnOpen {
		approval.Answer(st, port{fx})
		fx.settleModel()
		if err := fx.configure(); err != nil {
			return err
		}
		if err := m.pump(ctx, fx); err != nil {
			return err
		}
	}
	if fx.err != nil {
		return fx.err
	}
	st.Idle(fx.exit == nil && fx.s.Opened && !fx.s.Refused && !m.turn.Open && len(fx.stored) == 0 && len(fx.s.Background) == 0)
	st.SetBackground(fx.s.Background)
	m.turn.ReportActivity(st, m.turn.Open, fx.exit != nil, false, fx.stored)
	st.Compacting(m.tail.Compaction())
	return fx.save()
}

func (m *mapper) state(ctx context.Context, journal string) (saved, error) {
	if m.cached != nil && m.journal == journal {
		s := *m.cached
		s.Sending, s.Steering, s.Said, s.Background = slices.Clone(s.Sending), slices.Clone(s.Steering), slices.Clone(s.Said), slices.Clone(s.Background)
		return s, nil
	}
	raw, err := m.c.Log().State(ctx)
	if err != nil {
		return saved{}, err
	}
	m.journal = journal
	return decodeSaved(raw)
}

func (m *mapper) sync(ctx context.Context, session string, position int64) error {
	err := m.tail.Sync(ctx, m.c, session, position, &m.turn, chat.TailOptions{
		OpenOnOutput:     true,
		TrackAllCalls:    true,
		LoadRunningCalls: true,
		OnObserve: func(e chatlog.Entry, _ bool) {
			if _, ended := e.Data.(chatlog.End); ended {
				m.compacting = false
			} else if _, ok := chat.RecoverCompaction(session, e); ok {
				m.compacting = true
			}
		},
	})
	m.reopenAskedCompaction()
	return err
}

func (m *mapper) Working(ctx context.Context) (bool, error) {
	head, err := m.c.Log().Head(ctx)
	if err != nil {
		return false, err
	}
	if err := m.sync(ctx, head.AgentSession, 0); err != nil {
		return false, err
	}
	return m.turn.Open, nil
}

func (m *mapper) Steers(ctx context.Context) (bool, error) { return m.Working(ctx) }

func (m *mapper) Offered(agentConfig string) (string, []string) {
	return "", configOf(agentConfig).ids()
}

func (m *mapper) ResolveModel(_, id string) string { return id }

func (m *mapper) logf(format string, args ...any) {
	m.h.host.Logf("%s: chat %s: "+format, append([]any{m.h.def.ID(), m.c.ID()}, args...)...)
}

func (m *mapper) pump(ctx context.Context, fx *effects) error {
	return m.turn.Pump(ctx, fx.st, &fx.stored, chat.PumpOptions{
		Ready:      true,
		ActiveTurn: m.turn.Open,
		Steers:     m.turn.Compact == "",
		Steer: func(prompt chatlog.Input, parts []chatlog.Input) error {
			request := fmt.Sprintf("%s/%d", prompt.ID, fx.st.Head.Position)
			for _, part := range parts {
				fx.s.Steering = append(fx.s.Steering, steering{Input: part.ID, Request: request})
			}
			return fx.submit(sending{Request: request, Text: prompt.Text, Pictures: prompt.Pictures, Mode: steers})
		},
		Unanswered:   fx.s.steeringInputs(),
		StopOnSwitch: true,
		CancelHolds:  func() { approval.Cancel(fx.st, port{fx}) },
		SendCancel: func() (bool, error) {
			fx.s.Stopping = true
			fx.send(stop{})
			return true, nil
		},
		Reconcile: func(drift chat.Drift, _, _ bool) (chat.ReconcilePlan, error) {
			if drift.Tools && len(fx.s.Background) == 0 || fx.startsAgainForAKey() || fx.startsAgainForARelease() {
				return chat.ReconcilePlan{Action: chat.RestartWhenIdle}, nil
			}
			return chat.ReconcilePlan{Action: chat.Converged}, nil
		},
		Send: func(prompt chatlog.Input, _ chat.ReconcilePlan, preface string) error {
			if prompt.Compact != "" {
				m.tail.SetCompaction(fx.st.StartAskedCompaction(fx.s.Session, prompt, 0, fx.st.Now()))
				return fx.submit(sending{Request: prompt.ID, Compacts: true})
			}
			text := prompt.Text
			if preface != "" {
				text = preface + "\n\n" + text
			}
			return fx.submit(sending{Request: prompt.ID, Text: text, Pictures: prompt.Pictures, Mode: followUp})
		},
	})
}

type effects struct {
	m      *mapper
	st     *chat.Step
	s      saved
	config config
	stored []chatlog.Input
	got    chat.Received
	exit   *chat.Exit
	err    error
}

func (fx *effects) fail(err error) {
	if fx.err == nil {
		fx.err = err
	}
}

func (fx *effects) at() int64 {
	if fx.got.At != 0 {
		return fx.got.At
	}
	return fx.st.Now()
}

func (fx *effects) save() error {
	state, err := fx.s.encode()
	if err != nil {
		return err
	}
	if before := fx.m.cached; before == nil {
		fx.st.SetState(state)
	} else if was, err := before.encode(); err != nil || string(was) != string(state) {
		fx.st.SetState(state)
	}
	fx.m.cached = &fx.s
	config, err := json.Marshal(fx.config)
	if err != nil {
		return err
	}
	if string(config) != fx.st.Head.AgentConfig {
		fx.st.SetAgentConfig(string(config))
	}
	return nil
}

func (fx *effects) send(c command) { fx.st.Send(encode(c)) }

func (fx *effects) submit(s sending) error {
	line, err := fx.m.submission(s)
	if err != nil {
		return err
	}
	fx.st.Send(line)
	fx.s.Sending = append(fx.s.Sending, s)
	return nil
}

func (fx *effects) line(line []byte) {
	var m message
	if err := json.Unmarshal(line, &m); err != nil {
		fx.m.logf("attnx wrote a line attn cannot read: %v", err)
		return
	}
	if fx.config.StopOnOpen {
		switch m.Type {
		case "item", "text", "answer":
			return
		case "status":
			fx.config.StopOnOpen = m.Working
			return
		}
	}
	switch m.Type {
	case "problem":
		fx.problem(m)
	case "opened":
		fx.opened(m)
	case "lost":
		fx.lost()
	case "refused":
		if !fx.s.Opened {
			fx.refuse(m.Why)
			return
		}
		fx.m.logf("attnx refused a command: %s", m.Why)
	case "item":
		fx.item(m.ID, m.Item)
	case "text":
		fx.text(m.ID, m.At, m.Text)
	case "answer":
		fx.answer(m.Answer, m.Texts)
	case "position":
		fx.config.After, fx.s.Cut = m.After, 0
	case "status":
		fx.status(m)
	case "background":
		fx.background(m.Calls)
	case "submission":
		fx.submitted(m)
	case "event":
		if m.Event.Event == "modelCalled" {
			fx.st.ModelCalled(fx.at(), m.Event.modelCall())
		}
	}
}

func (fx *effects) problem(m message) {
	if fx.config.Problems[m.Server] == m.Why {
		return
	}
	problems := maps.Clone(fx.config.Problems)
	if problems == nil {
		problems = map[string]string{}
	}
	problems[m.Server] = m.Why
	fx.config.Problems = problems
	fx.note("problem/"+fx.st.Agent.ID+"/"+m.Server, fmt.Sprintf("attnx has a problem with the MCP server %s: %s", m.Server, m.Why))
}

func (fx *effects) note(id, text string) {
	fx.st.Change(chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeInfo, Text: text, At: fx.at()}})
}

func (fx *effects) opened(m message) {
	if m.Protocol != protocolVersion {
		fx.refuse(fmt.Sprintf("this attnx speaks protocol %d, and attn speaks %d", m.Protocol, protocolVersion))
		return
	}
	fx.s.Opened = true
	fx.st.SetAgentSession(fx.s.Session)
	fx.config.Models = nil
	for _, o := range m.Models {
		fx.config.Models = append(fx.config.Models, offered{ID: o.ref().String(), Window: o.ContextWindow})
	}
	if fx.st.Applied.Model != "" || len(fx.config.Models) == 0 {
		return
	}
	applied := fx.st.Applied
	applied.Model = fx.config.Models[0].ID
	fx.st.SetApplied(applied)
}

func (fx *effects) settleModel() {
	if took := fx.st.Applied.Model; fx.st.Desired.Model == "" && took != "" && !fx.st.Switching() {
		fx.st.SettleModel(fx.m.h.def.ID(), took, fx.st.Desired.Effort, nil)
		pausepoint.At(pausepoint.AttnxModelNoted)
	}
}

func (fx *effects) configure() error {
	want, has := fx.st.Desired, fx.st.Applied
	if fx.st.Switching() || want.Harness != fx.m.h.def.ID() || want.Model == "" {
		return nil
	}
	modelWaits := fx.startsAgainForAKey()
	if modelWaits {
		want.Model, want.Effort = has.Model, has.Effort
	}
	agentMode := fx.m.h.def.Modes[fx.st.PermissionMode()]
	if want.Model == has.Model && want.Effort == has.Effort && want.InstructionsVersion == has.InstructionsVersion && agentMode == has.AgentMode {
		return nil
	}
	setup, err := fx.m.setup(want, fx.m.c.Tools(want.Shows), fx.s.Dir, &has)
	if err != nil {
		return err
	}
	if !modelWaits && want.ToolsHash == has.ToolsHash {
		has.DesiredGen = fx.st.Head.DesiredGen
	}
	fx.st.SetApplied(has)
	fx.send(configure{Setup: setup})
	return nil
}

func (fx *effects) startsAgainForAKey() bool {
	p, known := providerOf(fx.st.Desired.Model)
	return known && !slices.Contains(fx.s.Keys, p.id) && len(fx.s.Background) == 0
}

func (fx *effects) startsAgainForARelease() bool {
	kept := fx.m.h.program.Kept()
	return kept != "" && kept != fx.s.Release && len(fx.s.Background) == 0
}

func (fx *effects) status(m message) {
	if m.Retry != nil && !fx.s.Retried {
		fx.s.Retried = true
		fx.note("retry/"+fx.st.Agent.ID+"/"+fmt.Sprint(fx.got.End), "Asking the model again: "+m.Retry.Error)
	}
	switch {
	case m.Working:
		fx.beganItself()
	case !fx.st.Ending():
		fx.withdrawSteers()
	}
}

func (fx *effects) withdrawSteers() {
	for _, in := range fx.s.Steering {
		fx.send(withdraw{Request: in.Request})
	}
}

func (fx *effects) submitted(m message) {
	if m.Status == "queued" {
		for i := range fx.s.Sending {
			fx.s.Sending[i].Taken = fx.s.Sending[i].Taken || fx.s.Sending[i].Request == m.Request
		}
		return
	}
	fx.placed(m.Request)
	if m.Status != "unanswered" || m.Entry != 0 {
		return
	}
	fx.s.Steering = slices.DeleteFunc(fx.s.Steering, func(in steering) bool { return in.Request == m.Request })
}

func (fx *effects) placed(request string) {
	fx.s.Sending = slices.DeleteFunc(fx.s.Sending, func(s sending) bool { return s.Request == request })
}

func (fx *effects) read(request string) {
	fx.placed(request)
	var parts []steering
	for _, in := range fx.s.Steering {
		if in.Request == request {
			parts = append(parts, in)
		}
	}
	fx.s.Steering = slices.DeleteFunc(fx.s.Steering, func(in steering) bool { return in.Request == request })
	for _, part := range parts {
		i := slices.IndexFunc(fx.stored, func(in chatlog.Input) bool { return in.ID == part.Input })
		if i >= 0 {
			fx.m.turn.Take(fx.st, &fx.stored, fx.stored[i], parts[0].Input, harness.BotTold{}, fx.at())
		}
	}
}

func (fx *effects) exited(exit chat.Exit) {
	fx.exit = &exit
	interrupted := fx.s.Background
	for _, task := range interrupted {
		fx.commandEnded(task.ID, chatlog.CallInterrupted)
	}
	fx.s.Background = nil
	if fx.st.Ending() {
		approval.Drop(fx.st, port{fx})
		if fx.m.turn.Open && fx.st.Switching() {
			fx.config.StopOnOpen = true
			fx.end("end/"+fx.st.Agent.ID, chatlog.End{Outcome: chatlog.CutShort, Calls: fx.m.tail.Unreturned(fx.s.Session)})
		} else {
			fx.s.Stopping = fx.m.turn.Open
		}
		return
	}
	reason := cmp.Or(exit.Stderr, fmt.Sprintf("attnx ended with %d", exit.Code))
	if exit.HostGone {
		reason = "the harness host is gone"
	}
	if fx.s.Refused {
		return
	}
	unsent := slices.ContainsFunc(fx.s.Sending, func(s sending) bool { return !s.Taken })
	left := fx.m.turn.Open || unsent || len(fx.stored) > 0 || len(interrupted) > 0
	if left || !fx.s.Opened {
		fx.m.logf("agent %s exited: %s", fx.st.Agent.ID, reason)
	}
	switch {
	case !left:
	case fx.s.Opened || exit.HostGone:
		if fx.s.Cut++; fx.s.Cut > maxCut {
			fx.refuse(reason)
			return
		}
		fx.st.Restart(true)
	default:
		fx.refuse(reason)
	}
}

func (fx *effects) refuse(reason string) {
	if fx.s.Refused {
		return
	}
	fx.s.Refused = true
	unsent := chat.NotStarted(fx.m.h.def.ID(), reason)
	unsent.NotStarted = !fx.s.Opened
	message := unsent.Why()
	fx.m.logf("the agent cannot run this chat: %s", reason)
	approval.Drop(fx.st, port{fx})
	if fx.m.turn.Open {
		end := chatlog.End{Outcome: chatlog.CutShort, NotStarted: unsent.NotStarted, Message: reason, Calls: fx.m.tail.Unreturned(fx.s.Session)}
		for _, s := range fx.s.Sending {
			if s.Mode == followUp && !s.Taken {
				end = unsent
				fx.st.Input(chatlog.MarkUnsent{ID: s.Request})
			}
		}
		fx.end("end/"+fx.st.Agent.ID, end)
	}
	fx.s.Sending, fx.s.Steering, fx.s.Cut = nil, nil, 0
	inputs, entries := chat.Unsent(fx.stored, unsent, fx.at())
	fx.st.Input(inputs...)
	fx.st.Change(entries...)
	fx.refuseCompactions(message)
	fx.stored = nil
	fx.st.RefuseStart(message)
	if fx.exit == nil && !fx.st.Ending() {
		fx.st.Stop()
	}
}

func (fx *effects) lost() {
	pausepoint.At(pausepoint.AttnxSessionLost)
	fx.st.ForgetAgentSession()
	fx.config.After = 0
	fx.config.StopOnOpen = false
	fx.st.Change(chatlog.Add{ID: "reset/" + fx.st.Agent.ID, Data: chatlog.Notice{Event: chatlog.NoticeReset, Text: "attnx could not find its session, so the next prompt starts a new one", At: fx.at()}})
	fx.refuse("attnx had no session to resume")
}

func (fx *effects) end(id string, end chatlog.End) {
	model := fx.st.Applied.Model
	if ref, ok := refOf(model); ok {
		end.Model = ref.Model
	}
	fx.settleCompaction(&end)
	fx.m.turn.Finish(fx.st, id, end, fx.at(), harness.ID(fx.m.h.def.ID()), false)
	fx.m.tail.ForgetReturned()
	fx.s.Stopping, fx.s.Retried, fx.s.Answer, fx.s.Said = false, false, 0, nil
}
