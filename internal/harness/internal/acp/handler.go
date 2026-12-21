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
)

var setupMethods = []string{acpconn.MethodInitialize, acpconn.MethodSessionNew, acpconn.MethodSessionResume, acpconn.MethodSessionLoad}

type handler struct {
	harness *Harness
	c       *chat.Chat
	agent   chat.Agent

	loaded  bool
	seen    int64
	newest  chatlog.Entry
	message string
	turn    chat.Turn
	usage   *acpconn.UsageUpdate
	caps    acpconn.AgentCapabilities

	calls        map[string]chatlog.Call
	afterStop    bool
	last         int64
	startup      string
	compaction   *chat.Compaction
	awaitingSize bool
	lastUsed     int64
	commands     []chatlog.SlashCommand
}

type sessionOpenMeta struct {
	Instructed          bool   `json:"instructed,omitempty"`
	InstructionsInSess  bool   `json:"instructions_in_session,omitempty"`
	InstructionsVersion int    `json:"instructions_version,omitempty"`
	ToolsHash           string `json:"tools_hash,omitempty"`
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
	// Message is nil when the line is no JSON-RPC.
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
	for _, w := range s.waits {
		for _, m := range methods {
			if w.Method == m {
				return &w
			}
		}
	}
	return nil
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
	argv := append([]string{executable}, def.Args...)
	return chat.Spawn{Argv: argv, Env: h.harness.agentEnv(executable, h.harness.inAttn(h.c.ID())), Dir: s.Dir}, nil
}

func (h *handler) Working(ctx context.Context) (bool, error) {
	waiting, err := h.c.Log().Waiting(ctx)
	if err != nil {
		return false, err
	}
	return slices.ContainsFunc(waiting, func(w chatlog.Wait) bool { return w.Method == acpconn.MethodSessionPrompt }), nil
}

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

func (h *handler) Step(st *chat.Step) error {
	h.agent = st.Agent
	defer func() { st.Compacting(h.compaction) }()
	ctx := h.harness.host.Life().Context()
	if err := h.sync(ctx, st.Head.Position); err != nil {
		return err
	}
	s := newStep(st, st.Stored)
	if !h.turn.Open && s.waiting(acpconn.MethodSessionPrompt) != nil && h.compaction != nil {
		h.turn.Open = true
		h.turn.Compact = cmp.Or(h.compaction.Of().Trigger, chatlog.CompactRequest)
		h.turn.CompactInput = h.compaction.InputID()
		h.turn.ReportedCompaction = !h.compaction.Open()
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
		if err := h.pump(s); err != nil {
			return err
		}
		st.Idle(s.session != "" && s.waiting(setupMethods...) == nil && !h.turn.Open && len(s.stored) == 0 && len(s.Holds()) == 0 && !h.hasActiveBackground())
	}
	idleCompact := h.turn.Compact == chatlog.CompactIdle || chat.OnlyIdleCompact(s.stored)
	working := ((h.turn.Open || s.waiting(acpconn.MethodSessionPrompt) != nil) && h.turn.Compact != chatlog.CompactIdle) || ((!s.exited || st.Ending()) && chat.HasWork(s.stored))
	turned := h.turn.TakeTurned()
	if working || turned || !idleCompact {
		st.Report(chat.Activity{Working: working, Turned: turned})
	}
	return nil
}

func (h *handler) take(s *step, got received) error {
	switch {
	case got.Exited != nil:
		s.exited = true
		if h.turn.Open && (h.turn.Own || s.waiting(acpconn.MethodSessionPrompt) != nil) {
			h.endRun(s, got, h.exitEnd(s, *got.Exited))
		} else {
			h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, "")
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
		h.caps = init.AgentCapabilities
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
		h.started(s, got, session.ConfigOptions, w.Input, true)
	case acpconn.MethodSessionResume, acpconn.MethodSessionLoad:
		if m.Error == nil {
			if loaded, err := acpconn.DecodeResult[acpconn.LoadSessionResult](m); err == nil {
				h.started(s, got, loaded.ConfigOptions, w.Input, false)
			}
			return nil
		}
		h.harness.host.Logf("%s: chat %s: %s refused: %v", h.harness.def.ID(), h.c.ID(), w.Method, m.Error)
		if w.Method == acpconn.MethodSessionResume && h.caps.LoadSession {
			params, meta := h.loadSession(s, s.session)
			return s.call(acpconn.MethodSessionLoad, params, meta)
		}
		return h.startOver(s, got.At)
	case acpconn.MethodSetConfigOption:
		set, err := acpconn.DecodeResult[acpconn.SetConfigOptionResult](m)
		if err != nil {
			now := h.harness.model(s.config)
			s.SettleModel(h.harness.def.ID(), now.ID, now.Effort, h.modelNotice(s, got, now, "could not switch the model: "+err.Error()))
			return nil
		}
		s.setConfig(set.ConfigOptions)
		h.applyConfigModel(s)
	case acpconn.MethodSessionPrompt:
		if h.turn.Open {
			h.endRun(s, got, h.promptEnd(s, m))
		}
	}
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
	tools, hasAttn := h.tools()
	prompt, meta, openMeta := h.instructions(s, hasAttn)
	return acpconn.NewSessionParams{Cwd: h.cwd(), MCPServers: tools, SystemPrompt: prompt, Meta: meta}, encodeOpenMeta(openMeta)
}

func (h *handler) loadSession(s *step, session string) (acpconn.LoadSessionParams, string) {
	tools, hasAttn := h.tools()
	prompt, meta, openMeta := h.instructions(s, hasAttn)
	return acpconn.LoadSessionParams{SessionID: session, Cwd: h.cwd(), MCPServers: tools, SystemPrompt: prompt, Meta: meta}, encodeOpenMeta(openMeta)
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

func (h *handler) instructions(s *step, hasAttn bool) (*acpconn.SystemPrompt, map[string]any, sessionOpenMeta) {
	openMeta := sessionOpenMeta{
		InstructionsInSess: h.takesInstructionsInSession(),
		ToolsHash:          s.Desired.ToolsHash,
	}
	if !openMeta.InstructionsInSess {
		return nil, nil, openMeta
	}
	openMeta.Instructed = true
	openMeta.InstructionsVersion = s.Desired.InstructionsVersion
	text := h.harness.host.Sessions().Instructions(h.c.ID(), hasAttn)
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

func (h *handler) tools() ([]acpconn.MCPServer, bool) {
	servers := []acpconn.MCPServer{}
	hasAttn := false
	if h.harness.def.HTTPTools {
		if tools, offered := h.harness.host.ChatTools(h.c.ID()); offered {
			auth := acpconn.HTTPHeader{Name: "Authorization", Value: "Bearer " + tools.Credential}
			servers = append(servers, acpconn.MCPServer{Type: "http", Name: tools.Name, URL: tools.URL, Headers: []acpconn.HTTPHeader{auth}})
			hasAttn = true
		}
	}
	if plugins := h.harness.host.PluginMCPServers(); len(plugins) > 0 {
		lookup := harness.UserEnvLookup(h.harness.host)
		sorted := slices.Clone(plugins)
		slices.SortFunc(sorted, func(a, b harness.MCPServer) int { return cmp.Compare(a.Name, b.Name) })
		for _, srv := range sorted {
			if srv.Name == "" || strings.EqualFold(srv.Name, "attn") {
				continue
			}
			switch {
			case srv.URL != "" && h.harness.def.HTTPTools:
				expanded := harness.ExpandEnvMap(srv.Headers, lookup)
				headers := make([]acpconn.HTTPHeader, 0, len(expanded))
				for _, k := range slices.Sorted(maps.Keys(expanded)) {
					headers = append(headers, acpconn.HTTPHeader{Name: k, Value: expanded[k]})
				}
				servers = append(servers, acpconn.MCPServer{Type: "http", Name: srv.Name, URL: srv.URL, Headers: headers})
			case srv.Command != "":
				expanded := harness.ExpandEnvMap(srv.Env, lookup)
				env := make([]acpconn.EnvVar, 0, len(expanded))
				for _, k := range slices.Sorted(maps.Keys(expanded)) {
					env = append(env, acpconn.EnvVar{Name: k, Value: expanded[k]})
				}
				servers = append(servers, acpconn.MCPServer{Name: srv.Name, Command: srv.Command, Args: slices.Clone(srv.Args), Env: env})
			}
		}
	}
	return servers, hasAttn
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
	if len(s.stored) > 0 {
		in := s.stored[0]
		s.Input(chatlog.Move{ID: in.ID, To: chatlog.InputUnsent})
		h.openRun(s, in, got.At)
		end := failedEnd(err)
		end.StopReason = chat.StopUnsent
		h.endRun(s, got, end)
		if len(s.stored) > 1 {
			inputs, entries := chat.Unsent(s.stored[1:], end.Message, got.At)
			s.Input(inputs...)
			s.Change(entries...)
		}
		s.RefuseStart(end.Message)
		s.stored = nil
	}
	h.harness.host.Logf("%s: chat %s: the agent refused its session: %v", h.harness.def.ID(), h.c.ID(), err)
	s.Stop()
}

func (h *handler) exitEnd(s *step, exit chat.Exit) chatlog.End {
	if prompt := s.waiting(acpconn.MethodSessionPrompt); prompt != nil && prompt.RPC > exit.Read {
		if prompt.Input != "" {
			s.Input(chatlog.MarkUnsent{ID: prompt.Input})
		}
		return chatlog.End{Outcome: chatlog.Failed, StopReason: chat.StopUnsent, Message: "the agent ended before it read these words"}
	}
	return chatlog.End{Outcome: chatlog.CutShort, Calls: h.unreturned()}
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
	call, err := h.heldCall(s, asked.ToolCall, at)
	if err != nil {
		return err
	}
	approval.Ask(s.Step, h.harness.host, h.c.ID(), call, lastingSubject(h.calls[asked.ToolCall.ToolCallID]), "", request, port{h, s})
	return s.failed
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

func (h *handler) heldCall(s *step, asked acpconn.ToolCall, at int64) (string, error) {
	id := callID(h.agent.ID, asked.ToolCallID)
	call, known, err := h.call(asked.ToolCallID)
	if err != nil {
		return "", err
	}
	if !known {
		call = chatlog.Call{Tool: chatlog.ToolOther, Status: chatlog.CallRunning, Started: at}
	}
	mergeCall(&call, &asked, at)
	h.calls[asked.ToolCallID] = call
	if known {
		s.Change(chatlog.Set{ID: id, Data: call})
		return id, nil
	}
	s.Change(chatlog.Add{ID: id, Data: call})
	h.newest = chatlog.Entry{ID: id, Data: call}
	return id, nil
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
		p.s.Say("refused/"+p.h.agent.ID+"/"+held.ID.String(), d.Text, harness.Steer)
	}
	if err := p.s.Reply(held.ID, acpconn.RequestPermissionResult{Outcome: outcome}); err != nil {
		p.s.failed = err
	}
}

func (p port) Show(id string, a chatlog.Approval) {
	toolCall, ours := strings.CutPrefix(id, callID(p.h.agent.ID, ""))
	if !ours {
		return
	}
	call, known, err := p.h.call(toolCall)
	if err != nil {
		p.s.failed = err
		return
	}
	if !known {
		return
	}
	call.Approval = &a
	p.h.calls[toolCall] = call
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
	if h.newest.Data != nil && h.newest.Data.Kind() == data.Kind() && (u.MessageID == "" || u.MessageID == h.message) {
		s.Change(chatlog.Append{ID: h.newest.ID, Text: u.Content.Text})
		return
	}
	id := "m/" + h.agent.ID + "/" + itoa(got.End)
	s.Change(chatlog.Add{ID: id, Data: data})
	h.newest, h.message = chatlog.Entry{ID: id, Data: data}, u.MessageID
}

func (h *handler) toolCall(s *step, kind string, u *acpconn.ToolCall, at int64) error {
	id := callID(h.agent.ID, u.ToolCallID)
	call, known, err := h.call(u.ToolCallID)
	if err != nil {
		return err
	}
	if !known {
		if kind != acpconn.UpdateToolCall || !h.turn.Open {
			return nil
		}
		call = chatlog.Call{Tool: chatlog.ToolOther, Status: chatlog.CallRunning, Started: at}
	}
	if u.Ended() && call.Approval != nil && call.Approval.State == chatlog.ApprovalWaiting {
		approval.CancelCall(s.Step, id, port{h, s})
		if s.failed != nil {
			return s.failed
		}
		call = h.calls[u.ToolCallID]
	}
	running := call.Status == chatlog.CallRunning
	mergeCall(&call, u, at)
	if call.Status == chatlog.CallRunning || h.turn.Open {
		h.calls[u.ToolCallID] = call
	} else {
		delete(h.calls, u.ToolCallID)
	}
	if running && call.Status == chatlog.CallDone && !movesOrDeletes(call) {
		h.c.ReportTool(call)
	}
	if known {
		s.Change(chatlog.Set{ID: id, Data: call})
		return nil
	}
	s.Change(chatlog.Add{ID: id, Data: call})
	h.newest = chatlog.Entry{ID: id, Data: call}
	return nil
}

func (h *handler) call(toolCall string) (chatlog.Call, bool, error) {
	if call, ok := h.calls[toolCall]; ok {
		return call, true, nil
	}
	e, found, err := h.c.Log().Entry(h.harness.host.Life().Context(), callID(h.agent.ID, toolCall))
	if err != nil || !found {
		return chatlog.Call{}, false, err
	}
	call, ok := e.Data.(chatlog.Call)
	return call, ok, nil
}

func callID(agent, toolCall string) string { return "c/" + agent + "/" + toolCall }

func (h *handler) catchUp(ctx context.Context, owed int64) (string, error) {
	_, hasAttn := h.tools()
	return chat.CatchUp(ctx, h.c.Log(), owed, hasAttn)
}

func (h *handler) pump(s *step) error {
	if s.waiting(acpconn.MethodSessionPrompt) != nil || (h.turn.Open && h.turn.Own) {
		_, err := h.turn.Cancel(s.Step, s.stored,
			func() { approval.Cancel(s.Step, port{h, s}) },
			func() (bool, error) {
				if s.failed != nil {
					return false, s.failed
				}
				return true, s.Notify(acpconn.MethodSessionCancel, acpconn.CancelParams{SessionID: s.session})
			},
		)
		if err != nil {
			return err
		}
		return s.failed
	}
	if s.Switching() {
		if !s.Ending() {
			s.Stop()
		}
		return nil
	}
	if s.session == "" || s.waiting(setupMethods...) != nil || s.Ending() {
		return nil
	}
	stored := s.stored
	hasInput := len(stored) > 0
	var in chatlog.Input
	if hasInput {
		in = stored[0]
		if interrupt := chat.FirstInterrupt(stored); interrupt != nil {
			in = *interrupt
		}
	}
	plan, err := s.Reconcile(hasInput, hasInput && in.Compact != "", func(drift chat.Drift) (chat.ReconcilePlan, error) {
		return h.reconcile(s, drift, hasInput, hasInput && in.Compact != "")
	})
	if err != nil {
		return err
	}
	if plan.Action == chat.Converging || plan.Action == chat.RestartWhenIdle || !hasInput {
		return nil
	}
	var prompt []acpconn.ContentBlock
	if in.Compact != "" {
		prompt = []acpconn.ContentBlock{acpconn.TextBlock(chat.CompactCommand)}
	} else {
		if plan.Action == chat.InjectPrompt {
			prompt = append(prompt, acpconn.TextBlock(plan.Instructions))
			applied := s.Applied
			applied.Instructed = true
			applied.InstructionsVersion = s.Desired.InstructionsVersion
			applied.DesiredGen = s.Head.DesiredGen
			s.SetApplied(applied)
		}
		if owed := s.Head.Owed; owed != nil {
			told, err := h.catchUp(h.harness.host.Life().Context(), *owed)
			if err != nil {
				return err
			}
			if told != "" {
				prompt = append(prompt, acpconn.TextBlock(told))
			}
			s.SetCaughtUp()
		}
		prompt = append(prompt, acpconn.TextBlock(in.Text))
	}
	if err := s.call(acpconn.MethodSessionPrompt, acpconn.PromptParams{SessionID: s.session, Prompt: prompt}, in.ID); err != nil {
		return err
	}
	pausepoint.At(pausepoint.ACPPromptOwed)
	s.Input(chatlog.Move{ID: in.ID, To: chatlog.InputSent})
	s.stored = slices.DeleteFunc(slices.Clone(stored), func(item chatlog.Input) bool { return item.ID == in.ID })
	h.openRun(s, in, h.c.Now())
	if in.Compact == "" {
		h.harness.host.Events().Prompt(harness.FromSession(h.c.ID()), h.harness.host.Clock().Now(), harness.Prompt{Text: in.Text, Live: true, Titles: true})
	}
	return nil
}

func (h *handler) openRun(s *step, in chatlog.Input, at int64) {
	if in.Compact != "" {
		before := h.beforeTokens()
		h.usage = nil
		h.awaitingSize = false
		h.compaction = s.StartCompactionFor(h.agent.ID, "in/"+in.ID, at, chatlog.NoticeCompacting, chatlog.Compaction{Trigger: in.Compact, Before: before})
	} else {
		h.awaitingSize = false
	}
	if added, ok := h.turn.Begin(s.Step, in, at); ok {
		h.newest = added
	}
	h.afterStop = false
}

func itoa(n int64) string { return strconv.FormatInt(n, 10) }

func (h *handler) endRun(s *step, got received, end chatlog.End) {
	if h.turn.Open && h.turn.Compact != "" {
		h.finishCompactRun(s, &end)
	} else {
		h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, "")
	}
	quiet := h.turn.Compact == chatlog.CompactIdle
	id := "end/" + h.agent.ID + "/" + itoa(got.End)
	if got.Exited != nil {
		id = "end/" + h.agent.ID + "/exit"
	}
	h.newest = h.turn.Finish(s.Step, id, end, got.At, h.harness.def.ID(), quiet)
	h.afterStop = end.Outcome == chatlog.Interrupted
	for toolCall, call := range h.calls {
		if call.Status != chatlog.CallRunning {
			delete(h.calls, toolCall)
		}
	}
}

func (h *handler) hasActiveBackground() bool {
	for _, call := range h.calls {
		if call.Task != "" && call.Status == chatlog.CallRunning {
			return true
		}
	}
	return false
}

func (h *handler) unreturned() []string {
	var ids []string
	for toolCall, call := range h.calls {
		if call.Status == chatlog.CallRunning {
			ids = append(ids, callID(h.agent.ID, toolCall))
		}
	}
	return ids
}

func (h *handler) sync(ctx context.Context, position int64) error {
	if !h.loaded {
		h.loaded, h.seen = true, position
		if err := h.load(ctx); err != nil {
			return err
		}
		h.c.ReportUsage(ctx)
		return nil
	}
	if position <= h.seen {
		return nil
	}
	read, err := h.c.Log().Changed(ctx, h.seen)
	if err != nil {
		return err
	}
	ended, answered := false, false
	for _, e := range read.Entries {
		h.observe(e)
		if end, ok := e.Data.(chatlog.End); ok {
			ended, answered = true, answered || end.Outcome == chatlog.Answered
		}
	}
	h.seen = read.Position
	if answered {
		h.harness.host.Events().Replied(h.c.ID())
	}
	if ended {
		h.c.ReportUsage(ctx)
	}
	return nil
}

func (h *handler) load(ctx context.Context) error {
	var err error
	if h.commands, err = chat.CommandsOf(ctx, h.c.Log(), string(h.harness.def.ID())); err != nil {
		return err
	}
	if h.agent.ID != "" {
		prefix := callID(h.agent.ID, "")
		calls, err := h.c.Log().EntriesWithPrefix(ctx, prefix)
		if err != nil {
			return err
		}
		for _, e := range calls.Entries {
			if call, ok := e.Data.(chatlog.Call); ok && call.Status == chatlog.CallRunning {
				if toolCall, ours := strings.CutPrefix(e.ID, prefix); ours {
					h.calls[toolCall] = call
				}
			}
		}
	}
	var run []chatlog.Entry
	ended := false
	contextKnown := false
	checkContext := func(e chatlog.Entry) {
		if contextKnown {
			return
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
	}
	before := int64(0)
	for {
		page, err := h.c.Log().Page(ctx, before, chat.PageSize)
		if err != nil {
			return err
		}
		h.seen = max(h.seen, page.Position)
		for i := len(page.Entries) - 1; i >= 0; i-- {
			e := page.Entries[i]
			if ended {
				checkContext(e)
				if contextKnown {
					return nil
				}
				continue
			}
			run = append(run, e)
			switch e.Data.(type) {
			case chatlog.User, chatlog.End:
				h.observeAll(run)
				for _, re := range run {
					checkContext(re)
				}
				if contextKnown {
					return nil
				}
				ended = true
			}
		}
		if len(page.Entries) < chat.PageSize {
			if !ended {
				h.observeAll(run)
			}
			return nil
		}
		before = page.Entries[0].Seq
	}
}

func (h *handler) observeAll(run []chatlog.Entry) {
	for j := len(run) - 1; j >= 0; j-- {
		h.observe(run[j])
	}
}

func (h *handler) observe(e chatlog.Entry) {
	if call, ok := e.Data.(chatlog.Call); ok {
		if toolCall, ours := strings.CutPrefix(e.ID, callID(h.agent.ID, "")); ours {
			if call.Status == chatlog.CallRunning {
				h.calls[toolCall] = call
			} else {
				delete(h.calls, toolCall)
			}
			if h.turn.Open && call.Approval != nil && call.Approval.State == chatlog.ApprovalRefused {
				h.turn.Refused = true
			}
		}
	}
	if c, ok := chat.RecoverCompaction(h.agent.ID, e); ok {
		compacted := c.Event() == chatlog.NoticeCompacted
		h.compaction, h.awaitingSize = c, compacted && c.Of().After == 0
		if compacted {
			h.lastUsed = c.Of().After
		}
	}
	if e.Seq <= h.last {
		return
	}
	h.last = e.Seq
	h.newest = e
	h.turn.Observe(e, true)
	switch d := e.Data.(type) {
	case chatlog.User:
		h.awaitingSize = false
		h.afterStop = false
	case chatlog.End:
		h.afterStop = d.Outcome == chatlog.Interrupted
		if d.Context != nil {
			h.lastUsed = d.Context.Used
		}
	case chatlog.Notice:
		if d.Model != nil && d.Model.Harness != "" && d.Model.Harness != string(h.harness.def.ID()) {
			h.commands = nil
		}
		if d.Event == chatlog.NoticeCommands && d.Commands != nil && (d.Commands.Harness == "" || d.Commands.Harness == string(h.harness.def.ID())) {
			h.commands = d.Commands.Items
		}
	}
}

func mergeCall(c *chatlog.Call, u *acpconn.ToolCall, at int64) {
	if u.Kind != nil {
		c.Tool = toolKind(*u.Kind)
		c.Name = *u.Kind
	}
	if u.Title != nil {
		if c.Tool == chatlog.ToolOther {
			if server, tool, ok := parseMCPTitle(*u.Title); ok {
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

func parseMCPTitle(title string) (server, tool string, ok bool) {
	rest, found := strings.CutPrefix(title, "mcp__")
	if !found {
		return "", "", false
	}
	server, tool, found = strings.Cut(rest, "__")
	if !found || server == "" || tool == "" {
		return "", "", false
	}
	return server, tool, true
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
	}
	if isNew {
		applied.Instructed = meta.Instructed
		if meta.Instructed {
			applied.InstructionsVersion = meta.InstructionsVersion
		}
	} else if meta.InstructionsInSess {
		applied.Instructed = meta.Instructed
		applied.InstructionsVersion = meta.InstructionsVersion
	} else {
		applied.Instructed = s.Applied.Instructed
		applied.InstructionsVersion = s.Applied.InstructionsVersion
	}
	s.SetApplied(applied)
	if s.Desired.Model == "" && now.ID != "" {
		s.SettleModel(h.harness.def.ID(), now.ID, cmp.Or(s.Desired.Effort, now.Effort), nil)
	}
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

func (h *handler) reconcile(s *step, drift chat.Drift, hasInput, isCompact bool) (chat.ReconcilePlan, error) {
	if s.waiting(acpconn.MethodSetConfigOption) != nil {
		return chat.ReconcilePlan{Action: chat.Converging}, nil
	}
	if drift.Tools && s.Applied.Agent == h.agent.ID && (s.session == "" || h.caps.SessionCapabilities.Resume != nil || h.caps.LoadSession) {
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
	if drift.Instructions && hasInput && !isCompact {
		_, hasAttn := h.tools()
		if text := h.harness.host.Sessions().Instructions(h.c.ID(), hasAttn); text != "" {
			return chat.ReconcilePlan{Action: chat.InjectPrompt, Instructions: text}, nil
		}
		applied := s.Applied
		applied.Instructed = true
		applied.InstructionsVersion = s.Desired.InstructionsVersion
		s.SetApplied(applied)
	}
	return chat.ReconcilePlan{Action: chat.Converged}, nil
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
			Description: strings.TrimSpace(c.Description),
			Hint:        hint,
		})
	}
	if slices.Equal(h.commands, cmds) {
		return
	}
	s.notes++
	id := fmt.Sprintf("cmds/%s/%d/%d", h.agent.ID, s.Head.Position, s.notes)
	s.Change(chatlog.Add{ID: id, Data: chatlog.Notice{
		Event:    chatlog.NoticeCommands,
		Commands: &chatlog.SlashCommands{Harness: string(h.harness.def.ID()), Items: cmds},
		At:       got.At,
	}})
	h.commands = cmds
}

func (h *handler) modelNotice(s *step, got received, model chatlog.Model, text string) *chatlog.Add {
	s.notes++
	id := fmt.Sprintf("model/%s/%d/%d", h.agent.ID, s.Head.Position, s.notes)
	return &chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeModel, Text: text, Model: &model, At: got.At}}
}
