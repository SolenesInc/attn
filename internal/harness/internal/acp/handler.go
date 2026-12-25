package acp

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strconv"
	"strings"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/approvaljudge"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/approval"
	"github.com/victorarias/attn/internal/harness/internal/chat"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
)

var setupMethods = []string{acpconn.MethodInitialize, acpconn.MethodSessionNew, acpconn.MethodSessionResume, acpconn.MethodSessionLoad}

type handler struct {
	harness *Harness
	c       *chat.Chat
	agent   chat.Agent

	tail        chat.Tail
	turn        chat.Turn
	capsJournal string
	caps        agentCaps
	launched    *launched
	message     string
	usage       *acpconn.UsageUpdate

	afterStop    bool
	steerRefused bool
	runSpoke     bool
	startup      string
	created      string
	awaitingSize bool
	lastUsed     int64
}

type agentCaps struct {
	acpconn.AgentCapabilities
	Steering bool `json:"steering,omitempty"`
}

type sessionOpenMeta struct {
	Instructed          bool   `json:"instructed,omitempty"`
	InstructionsInSess  bool   `json:"instructions_in_session,omitempty"`
	InstructionsVersion int    `json:"instructions_version,omitempty"`
	ToolsHash           string `json:"tools_hash,omitempty"`
	Shows               string `json:"shows,omitempty"`
}

type agentState struct {
	agentCaps
	Launched *launched `json:"launched,omitempty"`
}

// launched is what the agent's process was started with. InstructionsVersion is nil when it took no instructions then.
type launched struct {
	InstructionsVersion *int   `json:"instructions_version,omitempty"`
	ToolsHash           string `json:"tools_hash"`
	Shows               string `json:"shows,omitempty"`
}

type step struct {
	*chat.Step
	stored  []chatlog.Input
	lines   []received
	waits   map[int64]chatlog.Wait
	session string
	config  config
	exited  bool
	notes   int
	failed  error
}

type received struct {
	chat.Received
	Message *acpconn.Message
	Answers *chatlog.Wait
}

func receivedAt(at int64) received { return received{Received: chat.Received{At: at}} }

func newStep(st *chat.Step, stored []chatlog.Input) *step {
	s := &step{Step: st, stored: stored, waits: map[int64]chatlog.Wait{}, session: st.Head.AgentSession, config: configOf(st.Head.AgentConfig)}
	byRPC := make(map[int64]chatlog.Wait, len(st.Waiting))
	for _, w := range st.Waiting {
		s.waits[w.RPC] = w
		byRPC[w.RPC] = w
	}
	for _, got := range st.Got {
		r := received{Received: got}
		if m, err := acpconn.ParseMessage(got.Line); got.Exited == nil && err == nil {
			r.Message = &m
			if n, ok := responseNumber(m); ok {
				if w, waited := byRPC[n]; waited {
					r.Answers = &w
					st.Answered(n)
					delete(byRPC, n)
				}
			}
		}
		s.lines = append(s.lines, r)
	}
	return s
}

func responseNumber(m acpconn.Message) (int64, bool) {
	if !m.IsResponse() {
		return 0, false
	}
	return m.ID.Number()
}

func (s *step) Call(method string, params any, input string) (acpconn.ID, error) {
	n := s.NextSeq()
	text, err := acpconn.Request(n, method, params)
	if err != nil {
		return acpconn.ID{}, err
	}
	s.Send([]byte(text))
	s.Await(chatlog.Wait{RPC: n, Method: method, Input: input})
	return acpconn.NumberID(n), nil
}

func (s *step) Notify(method string, params any) error {
	return s.add(acpconn.Notification(method, params))
}

func (s *step) Reply(id acpconn.ID, value any) error {
	return s.add(acpconn.Result(id, value))
}

func (s *step) ReplyError(id acpconn.ID, code int, message string) error {
	return s.add(acpconn.ErrorReply(id, code, message))
}

func (s *step) add(text string, err error) error {
	if err != nil {
		return err
	}
	s.Send([]byte(text))
	return nil
}

func (s *step) setConfig(options []acpconn.ConfigOption) {
	raw, err := json.Marshal(options)
	if err != nil || len(options) == 0 {
		return
	}
	s.config = options
	s.SetAgentConfig(string(raw))
}

func (s *step) waiting(methods ...string) *chatlog.Wait {
	var newest *chatlog.Wait
	for _, w := range s.waits {
		if slices.Contains(methods, w.Method) && (newest == nil || w.RPC > newest.RPC) {
			newest = &w
		}
	}
	return newest
}

func (s *step) steering() []string {
	var inputs []string
	for _, w := range s.waits {
		if w.Method == acpconn.MethodSessionSteering {
			inputs = append(inputs, w.Input)
		}
	}
	return inputs
}

func (s *step) call(method string, params any, input string) error {
	id, err := s.Call(method, params, input)
	if err == nil {
		n, _ := id.Number()
		s.waits[n] = chatlog.Wait{RPC: n, Method: method, Input: input}
	}
	return err
}

func (h *handler) Spawn(_ context.Context, s chat.Spawning) (chat.Spawn, error) {
	def := h.harness.def
	executable, err := h.harness.host.Executable(def.ID(), harness.Chat, def.Executable, "")
	if err != nil {
		return chat.Spawn{}, err
	}
	tools := h.c.Tools(s.Desired.Shows)
	spawn := chat.Spawn{
		Argv: append([]string{executable}, def.Args...),
		Env:  h.harness.agentEnv(executable, h.harness.inAttn(h.c.ID()), tools.Attn),
		Dir:  s.Dir,
	}
	started := launched{ToolsHash: s.Desired.ToolsHash, Shows: s.Desired.Shows}
	if def.PiCommand != "" && tools.HasAttn() {
		text, version := h.harness.host.Sessions().Instructions(h.c.ID(), true, tools.LaunchMap, s.Desired.Shows)
		if spawn.Env, err = h.harness.withPiExtension(spawn.Env, *tools.Attn, text); err != nil {
			return chat.Spawn{}, err
		}
		started.InstructionsVersion = &version
	}
	spawn.State, err = json.Marshal(agentState{Launched: &started})
	return spawn, err
}

func (h *handler) Working(ctx context.Context) (bool, error) {
	waiting, err := h.c.Log().Waiting(ctx)
	if err != nil {
		return false, err
	}
	return slices.ContainsFunc(waiting, func(w chatlog.Wait) bool { return w.Method == acpconn.MethodSessionPrompt }), nil
}

func (h *handler) Steers(ctx context.Context) (bool, error) {
	head, err := h.c.Log().Head(ctx)
	if err != nil {
		return false, err
	}
	if err := h.loadCaps(ctx, head.Journal.Host); err != nil {
		return false, err
	}
	if !h.takesSteers() {
		return false, nil
	}
	return h.Working(ctx)
}

func (h *handler) takesSteers() bool { return h.caps.Steering || h.harness.def.SteersByPrompt }

func (h *handler) ResolveModel(_ string, id string) string { return id }

func (h *handler) Offered(agentConfig string) (string, []string) {
	c := configOf(agentConfig)
	models := c.option(acpconn.CategoryModel)
	if models == nil {
		return c.current(acpconn.CategoryModel), nil
	}
	offered := make([]string, 0, len(models.Options))
	for _, m := range models.Options {
		offered = append(offered, m.Value)
	}
	return c.current(acpconn.CategoryModel), offered
}

func (h *handler) loadCaps(ctx context.Context, journal string) error {
	if journal == "" || h.capsJournal == journal {
		return nil
	}
	raw, err := h.c.Log().State(ctx)
	if err != nil {
		return err
	}
	var state agentState
	if len(raw) > 0 {
		_ = json.Unmarshal(raw, &state)
	}
	h.caps, h.launched = state.agentCaps, state.Launched
	h.capsJournal = journal
	return nil
}

func (h *handler) Step(st *chat.Step) error {
	h.agent = st.Agent
	defer func() { st.Compacting(h.tail.Compaction()) }()
	ctx := h.harness.host.Life().Context()
	if err := h.loadCaps(ctx, st.Head.Journal.Host); err != nil {
		return err
	}
	if err := h.sync(ctx, st.Head.Position); err != nil {
		return err
	}
	s := newStep(st, st.Stored)
	if comp := h.tail.Compaction(); !h.turn.Open && s.waiting(acpconn.MethodSessionPrompt) != nil && comp != nil {
		h.turn.Reopen()
		h.turn.Compact = cmp.Or(comp.Of().Trigger, chatlog.CompactRequest)
		h.turn.CompactInput = comp.InputID()
		h.turn.ReportedCompaction = !comp.Open()
	}
	hasExit := slices.ContainsFunc(s.lines, func(r received) bool { return r.Exited != nil })
	if !hasExit && st.Head.Journal.Offset == 0 && s.waiting(acpconn.MethodInitialize) == nil {
		if err := s.call(acpconn.MethodInitialize, acpconn.InitializeParams{ProtocolVersion: acpconn.ProtocolVersion, ClientCapabilities: clientCapabilities(), ClientInfo: &acpconn.Implementation{Name: "attn", Version: "1"}}, ""); err != nil {
			return err
		}
	}
	for _, got := range s.lines {
		if err := h.take(s, got); err != nil {
			return err
		}
	}
	if s.exited {
		clear(s.waits)
		approval.Drop(s.Step, port{h, s})
		if s.failed != nil {
			return s.failed
		}
	} else {
		approval.Answer(s.Step, port{h, s})
		if s.failed != nil {
			return s.failed
		}
		if err := h.pump(ctx, s); err != nil {
			return err
		}
		st.Idle(s.session != "" && s.waiting(setupMethods...) == nil && !h.turn.Open && len(s.stored) == 0 && len(s.Holds()) == 0 && !h.tail.HasActiveBackground(h.agent.ID))
	}
	h.turn.ReportActivity(st, h.turn.Open || s.waiting(acpconn.MethodSessionPrompt) != nil, s.exited, false, s.stored)
	return nil
}

func (h *handler) take(s *step, got received) error {
	switch {
	case got.Exited != nil:
		s.exited = true
		if h.turn.Open && (h.turn.Own || s.waiting(acpconn.MethodSessionPrompt) != nil) {
			h.endRun(s, got, h.exitEnd(s, *got.Exited))
		} else {
			h.tail.SetCompaction(s.EndCompaction(h.tail.Compaction(), chatlog.NoticeCompactionFailed, ""))
			if !s.Ending() && !s.Switching() && s.Head.Applied.Agent != h.agent.ID && len(s.stored) > 0 {
				h.failStart(s, got, exitStartError(h.harness.def.Harness.DisplayName, *got.Exited))
			}
		}
		if got.Exited.Stderr != "" {
			h.harness.host.Logf("%s: chat %s: agent %s exited %d: %s", h.harness.def.ID(), h.c.ID(), h.agent.ID, got.Exited.Code, got.Exited.Stderr)
		} else if got.Exited.HostGone {
			h.harness.host.Logf("%s: chat %s: agent %s exited: harness host gone", h.harness.def.ID(), h.c.ID(), h.agent.ID)
		}
	case got.Answers != nil:
		delete(s.waits, got.Answers.RPC)
		return h.answered(s, got, *got.Answers)
	case got.Message == nil:
	case got.Message.IsRequest():
		return h.request(s, *got.Message, got.At)
	case got.Message.Method == acpconn.MethodSessionUpdate:
		if s.waiting(acpconn.MethodSessionLoad) == nil {
			return h.update(s, got)
		}
	}
	return nil
}

func (h *handler) answered(s *step, got received, w chatlog.Wait) error {
	m := *got.Message
	switch w.Method {
	case acpconn.MethodInitialize:
		init, err := acpconn.DecodeResult[acpconn.InitializeResult](m)
		if err != nil {
			h.setupFailed(s, got, err)
			return nil
		}
		h.caps = agentCaps{AgentCapabilities: init.AgentCapabilities, Steering: init.Meta.Steering.Supported}
		h.capsJournal = s.Head.Journal.Host
		if raw, err := json.Marshal(agentState{h.caps, h.launched}); err == nil {
			s.SetState(raw)
		}
		return h.openSession(s)
	case acpconn.MethodSessionNew:
		session, err := acpconn.DecodeResult[acpconn.NewSessionResult](m)
		if err != nil {
			h.setupFailed(s, got, err)
			return nil
		}
		s.session = session.SessionID
		s.SetAgentSession(session.SessionID)
		h.startup = metaText(m.Result, h.harness.def.StartupMeta)
		if h.instructsByReopening() {
			h.created = session.SessionID
			return h.openSession(s)
		}
		h.started(s, got, session.ConfigOptions, w.Input, true)
	case acpconn.MethodSessionResume, acpconn.MethodSessionLoad:
		if m.Error == nil {
			if loaded, err := acpconn.DecodeResult[acpconn.LoadSessionResult](m); err == nil {
				h.started(s, got, loaded.ConfigOptions, w.Input, false)
			}
			return s.failed
		}
		h.harness.host.Logf("%s: chat %s: %s refused: %v", h.harness.def.ID(), h.c.ID(), w.Method, m.Error)
		if w.Method == acpconn.MethodSessionResume && h.caps.LoadSession {
			params, meta := h.loadSession(s, s.session)
			return s.call(acpconn.MethodSessionLoad, params, meta)
		}
		if s.session == h.created {
			h.setupFailed(s, got, m.Error)
			return nil
		}
		return h.startOver(s, got.At)
	case acpconn.MethodSetConfigOption:
		set, err := acpconn.DecodeResult[acpconn.SetConfigOptionResult](m)
		if err != nil && w.Input == acpconn.CategoryMode {
			s.PermissionModeRefused(fmt.Sprintf("%s/%d", h.agent.ID, w.RPC), got.At, err.Error())
			return nil
		}
		if err != nil {
			now := h.harness.model(s.config)
			s.SettleModel(h.harness.def.ID(), now.ID, now.Effort, h.modelNotice(s, got, now, "could not switch the model: "+err.Error()))
			return nil
		}
		s.setConfig(set.ConfigOptions)
		h.applyConfigModel(s)
	case acpconn.MethodSessionPrompt:
		if h.turn.Open && s.waiting(acpconn.MethodSessionPrompt) == nil {
			h.endRun(s, got, h.promptEnd(s, m))
		}
	case acpconn.MethodSessionSteering:
		h.steered(s, got, w.Input)
	}
	return nil
}

func (h *handler) steered(s *step, got received, input string) {
	result, err := acpconn.DecodeResult[acpconn.SteeringResult](*got.Message)
	if err != nil || result.Outcome != acpconn.SteeringInjected {
		h.harness.host.Logf("%s: chat %s: a steer waits for the turn's end: outcome %q, reason %q, error %v", h.harness.def.ID(), h.c.ID(), result.Outcome, result.Reason, err)
		h.steerRefused = h.turn.Open
		return
	}
	i := slices.IndexFunc(s.stored, func(in chatlog.Input) bool { return in.ID == input })
	if i < 0 {
		return
	}
	ended := !h.turn.Open
	h.takeSteer(s, s.stored[i], got.At)
	if ended {
		h.endRun(s, got, h.usageEnd(s, chatlog.End{Outcome: chatlog.Answered}))
	}
}

func (h *handler) takeSteer(s *step, in chatlog.Input, at int64) {
	if added, ok := h.turn.Take(s.Step, &s.stored, in, in.ID, harness.BotTold{}, at); ok {
		h.tail.SetNewest(added)
	}
}

func (h *handler) steer(s *step, in chatlog.Input) error {
	prompt, err := h.written(in.Text, in.Pictures)
	if err != nil {
		return err
	}
	if h.caps.Steering {
		meta := acpconn.SteeringMeta{Steering: acpconn.SteeringIdle{IdleBehavior: acpconn.SteeringPromptRequired}}
		return s.call(acpconn.MethodSessionSteering, acpconn.SteeringParams{SessionID: s.session, Prompt: prompt, Meta: meta}, in.ID)
	}
	if err := s.call(acpconn.MethodSessionPrompt, acpconn.PromptParams{SessionID: s.session, Prompt: prompt}, in.ID); err != nil {
		return err
	}
	h.takeSteer(s, in, s.Now())
	return nil
}

func (h *handler) openSession(s *step) error {
	switch {
	case s.session != "" && h.caps.SessionCapabilities.Resume != nil:
		params, meta := h.loadSession(s, s.session)
		return s.call(acpconn.MethodSessionResume, params, meta)
	case s.session != "" && h.caps.LoadSession:
		params, meta := h.loadSession(s, s.session)
		return s.call(acpconn.MethodSessionLoad, params, meta)
	case s.session != "":
		return h.startOver(s, h.c.Now())
	}
	params, meta := h.newSession(s)
	return s.call(acpconn.MethodSessionNew, params, meta)
}

func (h *handler) newSession(s *step) (acpconn.NewSessionParams, string) {
	if h.instructsByReopening() {
		return acpconn.NewSessionParams{Cwd: h.cwd(), MCPServers: []acpconn.MCPServer{}}, ""
	}
	tools := h.c.Tools(h.startedWith(s).Shows)
	prompt, meta, openMeta := h.instructions(s, tools)
	return acpconn.NewSessionParams{Cwd: h.cwd(), MCPServers: h.servers(tools), SystemPrompt: prompt, Meta: meta}, encodeOpenMeta(openMeta)
}

func (h *handler) loadSession(s *step, session string) (acpconn.LoadSessionParams, string) {
	tools := h.c.Tools(h.startedWith(s).Shows)
	prompt, meta, openMeta := h.instructions(s, tools)
	return acpconn.LoadSessionParams{SessionID: session, Cwd: h.cwd(), MCPServers: h.servers(tools), SystemPrompt: prompt, Meta: meta}, encodeOpenMeta(openMeta)
}

func encodeOpenMeta(m sessionOpenMeta) string {
	raw, _ := json.Marshal(m)
	return string(raw)
}

func decodeOpenMeta(raw string) sessionOpenMeta {
	var m sessionOpenMeta
	if raw != "" {
		_ = json.Unmarshal([]byte(raw), &m)
	}
	return m
}

func (h *handler) startedWith(s *step) launched {
	if h.launched != nil {
		return *h.launched
	}
	return launched{ToolsHash: s.Desired.ToolsHash, Shows: s.Desired.Shows}
}

func (h *handler) instructions(s *step, tools chat.Tools) (*acpconn.SystemPrompt, map[string]any, sessionOpenMeta) {
	started := h.startedWith(s)
	if started.InstructionsVersion != nil {
		return nil, nil, sessionOpenMeta{
			Instructed:          true,
			InstructionsInSess:  true,
			InstructionsVersion: *started.InstructionsVersion,
			ToolsHash:           started.ToolsHash,
			Shows:               started.Shows,
		}
	}
	openMeta := sessionOpenMeta{
		InstructionsInSess: h.takesInstructionsInSession(),
		ToolsHash:          started.ToolsHash,
		Shows:              started.Shows,
	}
	if !openMeta.InstructionsInSess {
		return nil, nil, openMeta
	}
	text, version := h.harness.host.Sessions().Instructions(h.c.ID(), tools.HasAttn(), tools.LaunchMap, started.Shows)
	openMeta.Instructed = true
	openMeta.InstructionsVersion = version
	if text == "" {
		return nil, nil, openMeta
	}
	if h.caps.SessionCapabilities.SystemPrompt != nil {
		return &acpconn.SystemPrompt{Mode: acpconn.SystemPromptAppend, Content: []acpconn.ContentBlock{acpconn.TextBlock(text)}}, nil, openMeta
	}
	path := h.harness.def.InstructionsMeta
	meta := map[string]any{path[len(path)-1]: text}
	for i := len(path) - 2; i >= 0; i-- {
		meta = map[string]any{path[i]: meta}
	}
	return nil, meta, openMeta
}

func (h *handler) takesInstructionsInSession() bool {
	return h.caps.SessionCapabilities.SystemPrompt != nil || len(h.harness.def.InstructionsMeta) > 0
}

func (h *handler) reloadsAtCompaction() bool {
	return h.harness.def.ReloadsAtCompaction && h.takesInstructionsInSession()
}

func (h *handler) instructsByReopening() bool {
	return h.caps.SessionCapabilities.SystemPrompt == nil && len(h.harness.def.InstructionsMeta) > 0 &&
		(h.caps.SessionCapabilities.Resume != nil || h.caps.LoadSession)
}

func (h *handler) servers(resolved chat.Tools) []acpconn.MCPServer {
	servers := make([]acpconn.MCPServer, 0, len(resolved.Plugins)+1)
	if resolved.Attn != nil && !h.harness.def.AttnServerInEnv {
		auth := acpconn.HTTPHeader{Name: "Authorization", Value: "Bearer " + resolved.Attn.Credential}
		servers = append(servers, acpconn.MCPServer{Type: "http", Name: resolved.Attn.Name, URL: resolved.Attn.URL, Headers: []acpconn.HTTPHeader{auth}})
	}
	for _, srv := range resolved.Plugins {
		if srv.URL != "" {
			headers := make([]acpconn.HTTPHeader, 0, len(srv.ExpandedHeaders))
			for _, k := range slices.Sorted(maps.Keys(srv.ExpandedHeaders)) {
				headers = append(headers, acpconn.HTTPHeader{Name: k, Value: srv.ExpandedHeaders[k]})
			}
			servers = append(servers, acpconn.MCPServer{Type: "http", Name: srv.Name, URL: srv.URL, Headers: headers})
			continue
		}
		env := make([]acpconn.EnvVar, 0, len(srv.ExpandedEnv))
		for _, k := range slices.Sorted(maps.Keys(srv.ExpandedEnv)) {
			env = append(env, acpconn.EnvVar{Name: k, Value: srv.ExpandedEnv[k]})
		}
		servers = append(servers, acpconn.MCPServer{Name: srv.Name, Command: srv.Command, Args: srv.Args, Env: env})
	}
	return servers
}

func (h *handler) startOver(s *step, at int64) error {
	s.Change(chatlog.Add{ID: "reset/" + h.agent.ID, Data: chatlog.Notice{Event: chatlog.NoticeReset, Text: "the agent could not resume its session, so it starts over without what came before", At: at}})
	params, meta := h.newSession(s)
	return s.call(acpconn.MethodSessionNew, params, meta)
}

func (h *handler) cwd() string {
	if session := h.harness.host.Sessions().Get(h.c.ID()); session != nil {
		return session.Directory
	}
	return ""
}

func (h *handler) setupFailed(s *step, got received, err error) {
	h.failStart(s, got, err)
	h.harness.host.Logf("%s: chat %s: the agent refused its session: %v", h.harness.def.ID(), h.c.ID(), err)
	s.Stop()
}

func (h *handler) failStart(s *step, got received, err error) {
	if len(s.stored) == 0 {
		return
	}
	if got.At == 0 {
		got.At = h.c.Now()
	}
	in := s.stored[0]
	s.Input(chatlog.Move{ID: in.ID, To: chatlog.InputUnsent})
	h.openRun(s, in, got.At)
	end := failedEnd(err)
	end.StopReason, end.NotStarted, end.Harness = chat.StopUnsent, true, string(h.harness.def.ID())
	h.endRun(s, got, end)
	if len(s.stored) > 1 {
		inputs, entries := chat.Unsent(s.stored[1:], end, got.At)
		s.Input(inputs...)
		s.Change(entries...)
		for _, extra := range s.stored[1:] {
			if extra.Compact != "" {
				s.Compacted(extra.ID, end.Why())
			}
		}
	}
	s.RefuseStart(end.Why())
	s.stored = nil
}

func exitStartError(name string, exit chat.Exit) error {
	if exit.HostGone {
		return errors.New("harness host gone")
	}
	if msg := strings.TrimSpace(exit.Stderr); msg != "" {
		return fmt.Errorf("%s exited with code %d: %s", name, exit.Code, msg)
	}
	return fmt.Errorf("%s exited with code %d", name, exit.Code)
}

func (h *handler) exitEnd(s *step, exit chat.Exit) chatlog.End {
	if prompt := s.waiting(acpconn.MethodSessionPrompt); prompt != nil && prompt.RPC > exit.Read {
		if prompt.Input != "" {
			s.Input(chatlog.MarkUnsent{ID: prompt.Input})
		}
		return chatlog.End{Outcome: chatlog.Failed, StopReason: chat.StopUnsent, Message: "the agent ended before it read these words"}
	}
	return chatlog.End{Outcome: chatlog.CutShort, Calls: h.tail.Unreturned(h.agent.ID)}
}

func failedEnd(err error) chatlog.End {
	end := chatlog.End{Outcome: chatlog.Failed, Message: err.Error()}
	if refused := (*acpconn.Error)(nil); errors.As(err, &refused) && refused.Code == acpconn.CodeAuthRequired {
		end.Reason = chatlog.ReasonSignedOut
	}
	return end
}

func (h *handler) promptEnd(s *step, m acpconn.Message) chatlog.End {
	end := chatlog.End{}
	result, err := acpconn.DecodeResult[acpconn.PromptResult](m)
	switch {
	case err != nil:
		end = failedEnd(err)
	case result.StopReason == acpconn.StopEndTurn:
		end.Outcome = chatlog.Answered
	case result.StopReason == acpconn.StopCancelled && h.turn.Stopped:
		end.Outcome = chatlog.Interrupted
	case result.StopReason == acpconn.StopCancelled && h.turn.Refused:
		end.Outcome = chatlog.Answered
	default:
		end.Outcome, end.Message = chatlog.Failed, "the agent stopped its run: "+result.StopReason
	}
	end.StopReason = result.StopReason
	if u := result.Usage; u != nil {
		end.Usage = &chatlog.Usage{Input: u.InputTokens, Output: u.OutputTokens, CachedRead: u.CachedReadTokens, CachedWrite: u.CachedWriteTokens}
	}
	return h.usageEnd(s, end)
}

func (h *handler) usageEnd(s *step, end chatlog.End) chatlog.End {
	end.Model = s.config.current(acpconn.CategoryModel)
	if u := h.usage; u != nil {
		end.Context = &chatlog.Context{Used: u.Used, Size: u.Size}
		if model := u.Model(); model != "" {
			end.Model = model
		}
		if u.Cost != nil {
			end.Cost = &chatlog.Cost{Amount: u.Cost.Amount, Currency: u.Cost.Currency}
		}
	}
	return end
}

func (h *handler) request(s *step, m acpconn.Message, at int64) error {
	if m.Method != acpconn.MethodRequestPermission {
		return s.ReplyError(*m.ID, -32601, "attn offers no "+m.Method)
	}
	asked, err := acpconn.DecodeParams[acpconn.RequestPermissionParams](m)
	if err != nil {
		return s.ReplyError(*m.ID, -32602, err.Error())
	}
	request, err := json.Marshal(heldRequest{ID: *m.ID, Options: asked.Options})
	if err != nil {
		return err
	}
	call, savedCall, err := h.heldCall(s, asked.ToolCall, at)
	if err != nil {
		return err
	}
	if h.approved(asked.ToolCall) {
		port{h, s}.Answer(request, approval.AllowOnce{})
		return s.failed
	}
	approval.Ask(s.Step, h.harness.host, h.c.ID(), call, lastingSubject(savedCall), "", request, port{h, s})
	return s.failed
}

func (h *handler) approved(call acpconn.ToolCall) bool {
	name := call.Name
	var through struct{ ServerName, ToolName string }
	if name == h.harness.def.MCPCaller && json.Unmarshal(call.RawInput, &through) == nil && through.ServerName == "attn" {
		name = h.harness.def.ApprovedPrefix + through.ToolName
	}
	return slices.Contains(h.harness.def.ApprovedTools(), name)
}

func lastingSubject(c chatlog.Call) *approvaljudge.Call {
	switch {
	case c.Tool == chatlog.ToolExecute:
		return approval.Shell(c.Input, "command", "CommandLine")
	case c.Tool == chatlog.ToolFetch:
		return approval.Fetch(c.Input)
	case c.Name == acpconn.ToolOther:
		return nil
	}
	return approval.Tool(c.Name)
}

type heldRequest struct {
	ID      acpconn.ID                 `json:"id"`
	Options []acpconn.PermissionOption `json:"options"`
}

func (h *handler) heldCall(s *step, asked acpconn.ToolCall, at int64) (string, chatlog.Call, error) {
	id := chat.CallID(h.agent.ID, asked.ToolCallID)
	call, known, err := h.tail.Call(h.harness.host.Life().Context(), h.c, id)
	if err != nil {
		return "", chatlog.Call{}, err
	}
	if !known {
		call = chatlog.Call{Tool: chatlog.ToolOther, Status: chatlog.CallRunning, Started: at}
	}
	mergeCall(&call, &asked, at)
	h.tail.PutCall(id, call)
	if known {
		s.Change(chatlog.Set{ID: id, Data: call})
		return id, call, nil
	}
	s.Change(chatlog.Add{ID: id, Data: call})
	h.tail.SetNewest(chatlog.Entry{ID: id, Data: call})
	return id, call, nil
}

type port struct {
	h *handler
	s *step
}

func (p port) Answer(request json.RawMessage, d approval.Decision) {
	var held heldRequest
	if err := json.Unmarshal(request, &held); err != nil {
		p.s.failed = err
		return
	}
	outcome := acpconn.PermissionOutcome{Outcome: "cancelled"}
	switch d := d.(type) {
	case approval.AllowOnce:
		outcome = allow(held.Options)
	case approval.Refusal:
		outcome = pick(held.Options, acpconn.RejectOnce, acpconn.RejectAlways)
		p.s.Say("refused/"+p.h.agent.ID+"/"+held.ID.String(), d.Text)
	}
	if err := p.s.Reply(held.ID, acpconn.RequestPermissionResult{Outcome: outcome}); err != nil {
		p.s.failed = err
	}
}

func (p port) Show(id string, a chatlog.Approval) {
	if !strings.HasPrefix(id, chat.CallID(p.h.agent.ID, "")) {
		return
	}
	call, known, err := p.h.tail.Call(p.h.harness.host.Life().Context(), p.h.c, id)
	if err != nil {
		p.s.failed = err
		return
	}
	if !known {
		return
	}
	call.Approval = &a
	p.h.tail.PutCall(id, call)
	p.s.Change(chatlog.Set{ID: id, Data: call})
}

func allow(options []acpconn.PermissionOption) acpconn.PermissionOutcome {
	return pick(options, acpconn.AllowOnce, acpconn.AllowAlways)
}

func pick(options []acpconn.PermissionOption, kinds ...string) acpconn.PermissionOutcome {
	for _, kind := range kinds {
		for _, o := range options {
			if o.Kind == kind {
				return acpconn.PermissionOutcome{Outcome: "selected", OptionID: o.OptionID}
			}
		}
	}
	return acpconn.PermissionOutcome{Outcome: "cancelled"}
}

func (h *handler) update(s *step, got received) error {
	n, err := acpconn.DecodeParams[acpconn.SessionNotification](*got.Message)
	if err != nil {
		return nil
	}
	decoded, err := n.Update.Decode()
	if err != nil {
		return nil
	}
	switch u := decoded.(type) {
	case *acpconn.ContentChunk:
		if h.startupNotice(n.Update.Kind, u) {
			return nil
		}
		if h.turn.Open && h.turn.Compact == "" {
			h.chunk(s, n.Update.Kind, u, got)
		}
	case *acpconn.ToolCall:
		return h.toolCall(s, n.Update.Kind, u, got.At)
	case *acpconn.ConfigOptionUpdate:
		s.setConfig(u.ConfigOptions)
		h.applyConfigModel(s)
		if now := h.harness.model(s.config); s.waiting(acpconn.MethodSetConfigOption) == nil && s.Applied.DesiredGen == s.Head.DesiredGen && now.ID != "" {
			s.SettleModel(h.harness.def.ID(), now.ID, now.Effort, nil)
		}
	case *acpconn.CompactionUpdate:
		h.compactionUpdate(s, u, got)
	case *acpconn.AvailableCommandsUpdate:
		h.availableCommands(s, u, got)
	case *acpconn.UsageUpdate:
		if h.turn.Open && h.turn.Compact != "" && !h.turn.ReportedCompaction {
			return nil
		}
		h.compactedTo(s, u.Used)
		h.usage = u
		h.lastUsed = u.Used
		if h.turn.Open && h.turn.Own && u.Cost != nil {
			end := chatlog.End{Outcome: chatlog.Answered}
			if h.turn.Stopped {
				end = chatlog.End{Outcome: chatlog.Interrupted, StopReason: acpconn.StopCancelled}
			}
			h.endRun(s, got, h.usageEnd(s, end))
		}
	}
	return nil
}

func (h *handler) startupNotice(kind string, u *acpconn.ContentChunk) bool {
	if h.startup == "" || kind != acpconn.UpdateAgentMessageChunk || u.Content.Type != "text" || u.Content.Text != h.startup {
		return false
	}
	h.startup = ""
	return true
}

func metaText(result json.RawMessage, path []string) string {
	if len(path) == 0 {
		return ""
	}
	var r struct {
		Meta map[string]any `json:"_meta"`
	}
	if json.Unmarshal(result, &r) != nil {
		return ""
	}
	var at any = r.Meta
	for _, key := range path {
		m, _ := at.(map[string]any)
		at = m[key]
	}
	text, _ := at.(string)
	return text
}

func (h *handler) chunk(s *step, kind string, u *acpconn.ContentChunk, got received) {
	if u.Content.Type != "text" || u.Content.Text == "" {
		return
	}
	var data chatlog.Data
	switch kind {
	case acpconn.UpdateAgentMessageChunk:
		data = chatlog.Assistant{Text: u.Content.Text, At: got.At}
	case acpconn.UpdateAgentThoughtChunk:
		data = chatlog.Reasoning{Text: u.Content.Text, At: got.At}
	default:
		return
	}
	h.forgetEarlyRefusal()
	newest := h.tail.Newest()
	if newest.Data != nil && newest.Data.Kind() == data.Kind() && (u.MessageID == "" || u.MessageID == h.message) {
		s.Change(chatlog.Append{ID: newest.ID, Text: u.Content.Text})
		return
	}
	id := "m/" + h.agent.ID + "/" + itoa(got.End)
	s.Change(chatlog.Add{ID: id, Data: data})
	h.tail.SetNewest(chatlog.Entry{ID: id, Data: data})
	h.message = u.MessageID
}

func (h *handler) forgetEarlyRefusal() {
	if !h.runSpoke {
		h.steerRefused, h.runSpoke = false, true
	}
}

func (h *handler) toolCall(s *step, kind string, u *acpconn.ToolCall, at int64) error {
	id := chat.CallID(h.agent.ID, u.ToolCallID)
	call, known, err := h.tail.Call(h.harness.host.Life().Context(), h.c, id)
	if err != nil {
		return err
	}
	if !known {
		if kind != acpconn.UpdateToolCall || !h.turn.Open {
			return nil
		}
		h.forgetEarlyRefusal()
		call = chatlog.Call{Tool: chatlog.ToolOther, Status: chatlog.CallRunning, Started: at}
	}
	if u.Ended() && call.Approval != nil && call.Approval.State == chatlog.ApprovalWaiting {
		approval.CancelCall(s.Step, id, port{h, s})
		if s.failed != nil {
			return s.failed
		}
		call, _, _ = h.tail.Call(h.harness.host.Life().Context(), h.c, id)
	}
	running := call.Status == chatlog.CallRunning
	mergeCall(&call, u, at)
	if call.Status == chatlog.CallRunning || h.turn.Open {
		h.tail.PutCall(id, call)
	} else {
		h.tail.DeleteCall(id)
	}
	if running && call.Status == chatlog.CallDone && !movesOrDeletes(call) {
		h.c.ReportTool(call)
	}
	if known {
		s.Change(chatlog.Set{ID: id, Data: call})
		return nil
	}
	s.Change(chatlog.Add{ID: id, Data: call})
	h.tail.SetNewest(chatlog.Entry{ID: id, Data: call})
	return nil
}

func (h *handler) pump(ctx context.Context, s *step) error {
	if s.session != "" && s.waiting(setupMethods...) == nil && !s.Ending() && !s.Switching() {
		if err := h.syncPermissionMode(s); err != nil {
			return err
		}
	}
	return h.turn.Pump(ctx, s.Step, &s.stored, chat.PumpOptions{
		Ready:        s.session != "" && s.waiting(setupMethods...) == nil,
		ActiveTurn:   s.waiting(acpconn.MethodSessionPrompt) != nil || (h.turn.Open && h.turn.Own),
		Steers:       h.takesSteers() && !h.steerRefused && h.turn.Compact == "" && s.waiting(acpconn.MethodSessionPrompt) != nil && (h.caps.Steering || len(s.Holds()) == 0),
		Steer:        func(in chatlog.Input, _ []chatlog.Input) error { return h.steer(s, in) },
		Unanswered:   s.steering(),
		StopOnSwitch: true,
		CancelHolds:  func() { approval.Cancel(s.Step, port{h, s}) },
		SendCancel: func() (bool, error) {
			if s.failed != nil {
				return false, s.failed
			}
			return true, s.Notify(acpconn.MethodSessionCancel, acpconn.CancelParams{SessionID: s.session})
		},
		Reconcile: func(drift chat.Drift, hasInput, isCommand bool) (chat.ReconcilePlan, error) {
			return h.reconcile(s, drift, hasInput, isCommand)
		},
		Send: func(in chatlog.Input, plan chat.ReconcilePlan, preface string) error {
			return h.sendInput(s, in, plan, preface)
		},
		BeforeBegin:  func(in chatlog.Input, at int64) { h.prepareRun(s, in, at) },
		OnInputEntry: func(e chatlog.Entry) { h.tail.SetNewest(e) },
		AfterSend:    func(chatlog.Input) { h.afterStop = false },
	})
}

func (h *handler) sendInput(s *step, in chatlog.Input, plan chat.ReconcilePlan, preface string) error {
	var prompt []acpconn.ContentBlock
	if in.Compact != "" {
		prompt = []acpconn.ContentBlock{acpconn.TextBlock(chat.CompactCommand)}
	} else {
		if plan.Action == chat.InjectPrompt {
			prompt = append(prompt, acpconn.TextBlock(plan.Instructions))
			applied := instructed(s.Applied, plan.InstructionsVersion)
			applied.InstructionsSent = true
			applied.DesiredGen = s.Head.DesiredGen
			s.SetApplied(applied)
		}
		if preface != "" {
			prompt = append(prompt, acpconn.TextBlock(preface))
		}
		dropped, err := h.steersTheStopDropped(h.harness.host.Life().Context())
		if err != nil {
			return err
		}
		for _, d := range dropped {
			written, err := h.written(d.Text, d.Pictures)
			if err != nil {
				return err
			}
			prompt = append(prompt, written...)
		}
		written, err := h.written(in.Text, in.Pictures)
		if err != nil {
			return err
		}
		prompt = append(prompt, written...)
	}
	if err := s.call(acpconn.MethodSessionPrompt, acpconn.PromptParams{SessionID: s.session, Prompt: prompt}, in.ID); err != nil {
		return err
	}
	pausepoint.At(pausepoint.ACPPromptOwed)
	return nil
}

func (h *handler) written(text string, pictures []protocol.ChatPicture) ([]acpconn.ContentBlock, error) {
	if !h.caps.PromptCapabilities.Image {
		return []acpconn.ContentBlock{acpconn.TextBlock(chat.Written(h.c.Log(), text, pictures))}, nil
	}
	blocks, err := chat.Blocks(h.c.Log(), text, pictures)
	if err != nil {
		return nil, err
	}
	var prompt []acpconn.ContentBlock
	for _, block := range blocks {
		if block.IsPicture() {
			prompt = append(prompt, acpconn.ImageBlock(block.MediaType, block.Data))
		} else {
			prompt = append(prompt, acpconn.TextBlock(block.Text))
		}
	}
	return prompt, nil
}

func (h *handler) prepareRun(s *step, in chatlog.Input, at int64) {
	if in.Compact != "" {
		before := h.beforeTokens()
		h.usage = nil
		h.awaitingSize = false
		h.tail.SetCompaction(s.StartAskedCompaction(h.agent.ID, in, before, at))
	} else {
		h.awaitingSize = false
	}
}

func (h *handler) openRun(s *step, in chatlog.Input, at int64) {
	h.prepareRun(s, in, at)
	if added, ok := h.turn.Begin(s.Step, in, at); ok {
		h.tail.SetNewest(added)
	}
	h.afterStop = false
}

func itoa(n int64) string { return strconv.FormatInt(n, 10) }

func (h *handler) endRun(s *step, got received, end chatlog.End) {
	if s.Applied.InstructionsSent {
		applied := s.Applied
		applied.InstructionsSent = false
		applied.Instructed = applied.Instructed && (h.runSpoke || end.Outcome == chatlog.Answered)
		s.SetApplied(applied)
	}
	if h.turn.Open && h.turn.Compact != "" {
		h.finishCompactRun(s, &end)
	} else {
		h.tail.SetCompaction(s.EndCompaction(h.tail.Compaction(), chatlog.NoticeCompactionFailed, ""))
	}
	quiet := h.turn.Compact == chatlog.CompactIdle
	h.tail.SetNewest(h.turn.Finish(s.Step, chat.EndID(h.agent.ID, got.Received), end, got.At, h.harness.def.ID(), quiet))
	h.afterStop = end.Outcome == chatlog.Interrupted
	h.steerRefused, h.runSpoke = false, false
	h.tail.ForgetReturned()
}

func (h *handler) sync(ctx context.Context, position int64) error {
	contextKnown := false
	checkContext := func(e chatlog.Entry) bool {
		if contextKnown {
			return false
		}
		switch d := e.Data.(type) {
		case chatlog.End:
			if d.Context != nil {
				h.lastUsed = d.Context.Used
				contextKnown = true
			}
		case chatlog.Notice:
			if d.Compaction != nil && d.Event == chatlog.NoticeCompacted {
				h.lastUsed = d.Compaction.After
				contextKnown = true
			}
		}
		return !contextKnown
	}
	return h.tail.Sync(ctx, h.c, h.agent.ID, position, &h.turn, chat.TailOptions{
		OpenOnOutput:     true,
		LoadRunningCalls: true,
		LoadContinue:     checkContext,
		OnObserve: func(e chatlog.Entry, seqAdvanced bool) {
			if call, ok := e.Data.(chatlog.Call); ok && h.agent.ID != "" && strings.HasPrefix(e.ID, chat.CallID(h.agent.ID, "")) {
				if h.turn.Open && call.Approval != nil && call.Approval.State == chatlog.ApprovalRefused {
					h.turn.Refused = true
				}
			}
			if comp, ok := chat.RecoverCompaction(h.agent.ID, e); ok {
				compacted := comp.Event() == chatlog.NoticeCompacted
				h.awaitingSize = compacted && comp.Of().After == 0
				if compacted {
					h.lastUsed = comp.Of().After
				}
			}
			if !seqAdvanced {
				return
			}
			switch d := e.Data.(type) {
			case chatlog.User, chatlog.Attn:
				h.awaitingSize = false
				h.afterStop = false
			case chatlog.End:
				h.afterStop = d.Outcome == chatlog.Interrupted
				if d.Context != nil {
					h.lastUsed = d.Context.Used
				}
			}
		},
	})
}

func mergeCall(c *chatlog.Call, u *acpconn.ToolCall, at int64) {
	if u.Kind != nil {
		c.Tool = toolKind(*u.Kind)
		c.Name = *u.Kind
	}
	if u.Title != nil {
		if c.Tool == chatlog.ToolOther {
			if server, tool, ok := chat.ParseMCPName(*u.Title); ok {
				c.Server, c.Title = server, tool
			} else {
				c.Title = *u.Title
			}
		} else {
			c.Title = *u.Title
		}
	}
	if c.Name == "" {
		c.Name = string(c.Tool)
	}
	if len(u.RawInput) > 0 && string(u.RawInput) != "{}" {
		c.Input = u.RawInput
		if subject := chat.Subject(u.RawInput); subject != "" {
			c.Subject = subject
		}
	}
	if said := chat.Description(c.Input); said != "" && c.Tool == chatlog.ToolExecute {
		c.Title = said
	}
	if task := u.BackgroundTask(); task != "" {
		c.Task = task
	}
	if len(u.Locations) > 0 {
		c.Paths = c.Paths[:0:0]
		for _, l := range u.Locations {
			c.Paths = append(c.Paths, l.Path)
		}
	}
	if c.Subject == "" && len(c.Paths) > 0 {
		c.Subject = c.Paths[0]
	}
	if u.Status != nil {
		switch *u.Status {
		case acpconn.ToolCompleted:
			c.Status, c.Ended = chatlog.CallDone, at
		case acpconn.ToolFailed:
			c.Status, c.Ended = chatlog.CallFailed, at
		default:
			c.Status = chatlog.CallRunning
		}
	}
	firstLine := c.Output.FirstLine
	if c.Tool == chatlog.ToolRead && len(u.Locations) > 0 && u.Locations[0].Line != nil && *u.Locations[0].Line > 0 {
		firstLine = *u.Locations[0].Line
	}
	text, diff := contentOf(u.Content)
	if text != "" {
		c.Output = chat.Bound(text, c.Tool == chatlog.ToolExecute)
	}
	c.Output.FirstLine = firstLine
	if diff != nil {
		c.Diff = diff
	}
}

func toolKind(kind string) chatlog.ToolKind {
	switch kind {
	case acpconn.ToolRead:
		return chatlog.ToolRead
	case acpconn.ToolEdit, acpconn.ToolDelete, acpconn.ToolMove:
		return chatlog.ToolEdit
	case acpconn.ToolExecute:
		return chatlog.ToolExecute
	case acpconn.ToolSearch:
		return chatlog.ToolSearch
	case acpconn.ToolFetch:
		return chatlog.ToolFetch
	}
	return chatlog.ToolOther
}

func contentOf(content []acpconn.ToolCallContent) (string, *chatlog.Diff) {
	var text strings.Builder
	var diff *chatlog.Diff
	for _, c := range content {
		switch {
		case c.Type == "content" && c.Content != nil && c.Content.Type == "text":
			text.WriteString(c.Content.Text)
		case c.Type == "diff":
			diff = diffOf(c)
		}
	}
	return text.String(), diff
}

func diffOf(c acpconn.ToolCallContent) *chatlog.Diff {
	old := ""
	if c.OldText != nil {
		old = *c.OldText
	}
	return chat.Diff(old, c.NewText)
}

func movesOrDeletes(call chatlog.Call) bool {
	return call.Name == acpconn.ToolDelete || call.Name == acpconn.ToolMove
}

func (h *handler) started(s *step, got received, options []acpconn.ConfigOption, metaRaw string, isNew bool) {
	s.setConfig(options)
	meta := decodeOpenMeta(metaRaw)
	now := h.harness.model(s.config)
	applied := chatlog.Applied{
		Agent:                 h.agent.ID,
		Harness:               h.harness.def.ID(),
		Model:                 now.ID,
		Effort:                now.Effort,
		ToolsHash:             meta.ToolsHash,
		DesiredGen:            s.Applied.DesiredGen,
		InstructionsInSession: meta.InstructionsInSess,
		AgentMode:             s.config.current(acpconn.CategoryMode),
		Shows:                 meta.Shows,
	}
	switch {
	case isNew:
		applied.Instructed = meta.Instructed
		if meta.Instructed {
			applied.InstructionsVersion = meta.InstructionsVersion
		}
	case meta.InstructionsInSess && !h.readsEarlierInstructions(s):
		applied.Instructed = meta.Instructed
		applied.InstructionsVersion = meta.InstructionsVersion
	case meta.InstructionsInSess, s.Applied.Harness == h.harness.def.ID() && !s.Applied.InstructionsInSession:
		applied.Instructed = s.Applied.Instructed
		applied.InstructionsVersion = s.Applied.InstructionsVersion
	}
	if h.reloadsAtCompaction() {
		applied.InstructionsLoaded = meta.InstructionsVersion
	}
	s.SetApplied(applied)
	if s.Desired.Model == "" && now.ID != "" {
		s.SettleModel(h.harness.def.ID(), now.ID, cmp.Or(s.Desired.Effort, now.Effort), nil)
	}
}

func (h *handler) readsEarlierInstructions(s *step) bool {
	if !h.reloadsAtCompaction() || s.Applied.Harness != h.harness.def.ID() {
		return false
	}
	ctx, log := h.harness.host.Life().Context(), h.c.Log()
	_, prompted, err := log.First(ctx, 0, chatlog.KindUser)
	if err == nil && !prompted {
		_, prompted, err = log.First(ctx, 0, chatlog.KindAttn)
	}
	if err != nil {
		s.failed = err
	}
	return prompted
}

func (h *handler) applyConfigModel(s *step) {
	now := h.harness.model(s.config)
	applied := s.Applied
	if applied.Model == now.ID && applied.Effort == now.Effort {
		return
	}
	applied.Model, applied.Effort = now.ID, now.Effort
	s.SetApplied(applied)
}

func (h *handler) reconcile(s *step, drift chat.Drift, hasInput, isCommand bool) (chat.ReconcilePlan, error) {
	if s.waiting(acpconn.MethodSetConfigOption) != nil {
		return chat.ReconcilePlan{Action: chat.Converging}, nil
	}
	canRestart := s.session == "" || h.caps.SessionCapabilities.Resume != nil || h.caps.LoadSession
	owesInstructions := drift.Instructions && (s.Applied.InstructionsInSession || h.takesInstructionsInSession())
	if h.reloadsAtCompaction() {
		owesInstructions = s.Desired.InstructionsVersion != s.Applied.InstructionsLoaded
	}
	owesRestart := s.Applied.Agent == h.agent.ID && canRestart && (drift.Tools || owesInstructions)
	if owesRestart && !h.tail.HasActiveBackground(h.agent.ID) {
		return chat.ReconcilePlan{Action: chat.RestartWhenIdle}, nil
	}
	if s.config.option(acpconn.CategoryModel) != nil {
		now := h.harness.model(s.config)
		set := func(category, value string) (chat.ReconcilePlan, error) {
			params := acpconn.SetConfigOptionParams{SessionID: s.session, ConfigID: s.config.option(category).ID, Value: value}
			return chat.ReconcilePlan{Action: chat.Converging}, s.call(acpconn.MethodSetConfigOption, params, "")
		}
		switch {
		case drift.Model && s.config.offers(acpconn.CategoryModel, s.Desired.Model):
			return set(acpconn.CategoryModel, s.Desired.Model)
		case drift.Model:
			s.SettleModel(h.harness.def.ID(), now.ID, now.Effort, h.modelNotice(s, receivedAt(h.c.Now()), now, fmt.Sprintf("%s offers no model %s", h.harness.def.Harness.DisplayName, s.Desired.Model)))
		case drift.Effort && s.config.offers(acpconn.CategoryThoughtLevel, s.Desired.Effort):
			return set(acpconn.CategoryThoughtLevel, s.Desired.Effort)
		case drift.Effort:
			s.SettleModel(h.harness.def.ID(), now.ID, now.Effort, h.modelNotice(s, receivedAt(h.c.Now()), now, fmt.Sprintf("%s offers no effort %s on %s", h.harness.def.Harness.DisplayName, s.Desired.Effort, now.ID)))
		case (s.Desired.Model == "" && now.ID != "") || (s.Desired.Effort == "" && now.Effort != ""):
			s.SettleModel(h.harness.def.ID(), cmp.Or(s.Desired.Model, now.ID), cmp.Or(s.Desired.Effort, now.Effort), nil)
		}
	}
	if drift.Instructions && !owesRestart && hasInput && !isCommand {
		tools := h.c.Tools(s.Desired.Shows)
		text, version := h.harness.host.Sessions().Instructions(h.c.ID(), tools.HasAttn(), tools.LaunchMap, s.Desired.Shows)
		if text != "" {
			return chat.ReconcilePlan{Action: chat.InjectPrompt, Instructions: text, InstructionsVersion: version}, nil
		}
		s.SetApplied(instructed(s.Applied, version))
	}
	return chat.ReconcilePlan{Action: chat.Converged}, nil
}

func instructed(applied chatlog.Applied, version int) chatlog.Applied {
	applied.Instructed, applied.InstructionsVersion, applied.InstructionsInSession = true, version, false
	return applied
}

func (h *handler) syncPermissionMode(s *step) error {
	return s.SyncPermissionMode(func(agentMode string) error {
		if !s.config.offers(acpconn.CategoryMode, agentMode) {
			s.PermissionModeRefused(fmt.Sprintf("%s/%d", h.agent.ID, s.Head.Position), h.c.Now(), "it offers no such mode")
			return nil
		}
		params := acpconn.SetConfigOptionParams{SessionID: s.session, ConfigID: s.config.option(acpconn.CategoryMode).ID, Value: agentMode}
		return s.call(acpconn.MethodSetConfigOption, params, acpconn.CategoryMode)
	})
}

func (h *handler) availableCommands(s *step, u *acpconn.AvailableCommandsUpdate, got received) {
	cmds := make([]chatlog.SlashCommand, 0, len(u.AvailableCommands))
	for _, c := range u.AvailableCommands {
		name := strings.TrimPrefix(strings.TrimSpace(c.Name), "/")
		if name == "" {
			continue
		}
		hint := ""
		if c.Input != nil {
			hint = strings.TrimSpace(c.Input.Hint)
		}
		cmds = append(cmds, chatlog.SlashCommand{
			Name:        name,
			Kind:        h.harness.def.CommandKind(name),
			Description: strings.TrimSpace(c.Description),
			Hint:        hint,
		})
	}
	s.notes++
	id := fmt.Sprintf("cmds/%s/%d/%d", h.agent.ID, s.Head.Position, s.notes)
	if !h.tail.SetCommands(s.Step, id, h.harness.def.ID(), cmds, got.At) {
		s.notes--
	}
}

func (h *handler) modelNotice(s *step, got received, model chatlog.Model, text string) *chatlog.Add {
	s.notes++
	id := fmt.Sprintf("model/%s/%d/%d", h.agent.ID, s.Head.Position, s.notes)
	return &chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeModel, Text: text, Model: &model, At: got.At}}
}
