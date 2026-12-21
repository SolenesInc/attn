package acp

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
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
	run     *openRun
	usage   *acpconn.UsageUpdate
	model   *chatlog.Model
	caps    acpconn.AgentCapabilities
	turned  bool

	calls        map[string]chatlog.Call
	afterStop    bool
	last         int64
	unprompted   bool
	startup      string
	compaction   *chat.Compaction
	awaitingSize bool
	given        int
	sent         int
	lastUsed     int64
}

type openRun struct {
	stopped            bool
	cancelled          bool
	own                bool
	compact            chatlog.CompactTrigger
	compactInput       string
	reportedCompaction bool
}

type step struct {
	*chat.Step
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

func newStep(st *chat.Step) *step {
	s := &step{Step: st, waits: map[int64]chatlog.Wait{}, session: st.Head.AgentSession, config: configOf(st.Head.AgentConfig)}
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

func (h *handler) InstructionsInSystem() bool { return false }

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
	s := newStep(st)
	if h.run == nil && s.waiting(acpconn.MethodSessionPrompt) != nil && h.compaction != nil {
		h.run = &openRun{
			compact:            cmp.Or(h.compaction.Of().Trigger, chatlog.CompactRequest),
			compactInput:       h.compaction.InputID(),
			reportedCompaction: !h.compaction.Open(),
		}
	}
	stored, err := h.c.Log().Stored(ctx)
	if err != nil {
		return err
	}
	st.Report(chat.Activity{Working: s.waiting(acpconn.MethodSessionPrompt) != nil || len(stored) > 0 || h.run != nil && h.run.own, Turned: h.turned})
	h.turned = false
	if st.Head.Journal.Offset == 0 && s.waiting(acpconn.MethodInitialize) == nil {
		if err := s.call(acpconn.MethodInitialize, acpconn.InitializeParams{ProtocolVersion: acpconn.ProtocolVersion, ClientCapabilities: clientCapabilities(), ClientInfo: &acpconn.Implementation{Name: "attn", Version: "1"}}, ""); err != nil {
			return err
		}
	}
	for _, got := range s.lines {
		if err := h.take(s, got, stored); err != nil {
			return err
		}
	}
	if s.exited {
		approval.Drop(s.Step, port{h, s})
		return s.failed
	}
	approval.Answer(s.Step, port{h, s})
	if s.failed != nil {
		return s.failed
	}
	return h.pump(s, stored)
}

func (h *handler) take(s *step, got received, stored []chatlog.Input) error {
	switch {
	case got.Exited != nil:
		s.exited = true
		if h.run != nil && (h.run.own || s.waiting(acpconn.MethodSessionPrompt) != nil) {
			h.endRun(s, got, h.exitEnd(s, *got.Exited))
		} else {
			h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, "")
		}
		if got.Exited.Stderr != "" {
			h.harness.host.Logf("%s: chat %s: agent %s exited %d: %s", h.harness.def.ID(), h.c.ID(), h.agent.ID, got.Exited.Code, got.Exited.Stderr)
		}
	case got.Answers != nil:
		delete(s.waits, got.Answers.RPC)
		return h.answered(s, got, *got.Answers, stored)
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

func (h *handler) answered(s *step, got received, w chatlog.Wait, stored []chatlog.Input) error {
	m := *got.Message
	switch w.Method {
	case acpconn.MethodInitialize:
		init, err := acpconn.DecodeResult[acpconn.InitializeResult](m)
		if err != nil {
			h.setupFailed(s, got, err, stored)
			return nil
		}
		h.caps = init.AgentCapabilities
		return h.openSession(s)
	case acpconn.MethodSessionNew:
		session, err := acpconn.DecodeResult[acpconn.NewSessionResult](m)
		if err != nil {
			h.setupFailed(s, got, err, stored)
			return nil
		}
		s.session = session.SessionID
		s.SetAgentSession(session.SessionID)
		h.unprompted = true
		h.gaveInSession(s, got.At)
		h.startup = metaText(m.Result, h.harness.def.StartupMeta)
		h.started(s, got, session.ConfigOptions)
	case acpconn.MethodSessionResume, acpconn.MethodSessionLoad:
		if m.Error == nil {
			if loaded, err := acpconn.DecodeResult[acpconn.LoadSessionResult](m); err == nil {
				h.gaveInSession(s, got.At)
				h.started(s, got, loaded.ConfigOptions)
			}
			return nil
		}
		h.harness.host.Logf("%s: chat %s: %s refused: %v", h.harness.def.ID(), h.c.ID(), w.Method, m.Error)
		if w.Method == acpconn.MethodSessionResume && h.caps.LoadSession {
			return s.call(acpconn.MethodSessionLoad, h.loadSession(s.session), "")
		}
		return h.startOver(s, got.At)
	case acpconn.MethodSetConfigOption:
		set, err := acpconn.DecodeResult[acpconn.SetConfigOptionResult](m)
		if err != nil {
			h.noteModel(s, got, h.harness.model(s.config), "could not switch the model: "+err.Error())
			return nil
		}
		s.setConfig(set.ConfigOptions)
	case acpconn.MethodSessionPrompt:
		if h.run != nil {
			h.endRun(s, got, h.promptEnd(s, m))
		}
	}
	return nil
}

func (h *handler) openSession(s *step) error {
	switch {
	case s.session != "" && h.caps.SessionCapabilities.Resume != nil:
		return s.call(acpconn.MethodSessionResume, h.loadSession(s.session), "")
	case s.session != "" && h.caps.LoadSession:
		return s.call(acpconn.MethodSessionLoad, h.loadSession(s.session), "")
	case s.session != "":
		return h.startOver(s, h.c.Now())
	}
	return s.call(acpconn.MethodSessionNew, h.newSession(), "")
}

func (h *handler) newSession() acpconn.NewSessionParams {
	tools := h.tools()
	prompt, meta := h.instructions(tools)
	return acpconn.NewSessionParams{Cwd: h.cwd(), MCPServers: tools, SystemPrompt: prompt, Meta: meta}
}

func (h *handler) loadSession(session string) acpconn.LoadSessionParams {
	tools := h.tools()
	prompt, meta := h.instructions(tools)
	return acpconn.LoadSessionParams{SessionID: session, Cwd: h.cwd(), MCPServers: tools, SystemPrompt: prompt, Meta: meta}
}

func (h *handler) instructions(tools []acpconn.MCPServer) (*acpconn.SystemPrompt, map[string]any) {
	if !h.takesInstructionsInSession() {
		return nil, nil
	}
	path := h.harness.def.InstructionsMeta
	h.sent = h.c.InstructionsVersion()
	text := h.harness.host.Sessions().Instructions(h.c.ID(), len(tools) > 0)
	if text == "" {
		return nil, nil
	}
	if h.caps.SessionCapabilities.SystemPrompt != nil {
		return &acpconn.SystemPrompt{Mode: acpconn.SystemPromptAppend, Content: []acpconn.ContentBlock{acpconn.TextBlock(text)}}, nil
	}
	meta := map[string]any{path[len(path)-1]: text}
	for i := len(path) - 2; i >= 0; i-- {
		meta = map[string]any{path[i]: meta}
	}
	return nil, meta
}

func (h *handler) takesInstructionsInSession() bool {
	return h.caps.SessionCapabilities.SystemPrompt != nil || len(h.harness.def.InstructionsMeta) > 0
}

func (h *handler) promptInstructions(s *step, input string) []acpconn.ContentBlock {
	want, held := h.c.InstructionsVersion(), h.given
	if h.takesInstructionsInSession() {
		held = max(held, h.sent)
	}
	if want <= held && (!h.unprompted || h.takesInstructionsInSession()) {
		return nil
	}
	text := h.harness.host.Sessions().Instructions(h.c.ID(), len(h.tools()) > 0)
	if text == "" {
		return nil
	}
	if want > h.given {
		s.Change(chat.GaveInstructions(h.agent.ID+"/"+input, want, h.c.Now()))
		h.given = want
	}
	return []acpconn.ContentBlock{acpconn.TextBlock(text)}
}

func (h *handler) gaveInSession(s *step, at int64) {
	if h.sent > h.given {
		s.Change(chat.GaveInstructions(h.agent.ID, h.sent, at))
		h.given = h.sent
	}
}

func (h *handler) tools() []acpconn.MCPServer {
	tools, offered := h.harness.host.ChatTools(h.c.ID())
	if !offered {
		return []acpconn.MCPServer{}
	}
	if !h.harness.def.HTTPTools {
		return []acpconn.MCPServer{}
	}
	auth := acpconn.HTTPHeader{Name: "Authorization", Value: "Bearer " + tools.Credential}
	return []acpconn.MCPServer{{Type: "http", Name: tools.Name, URL: tools.URL, Headers: []acpconn.HTTPHeader{auth}}}
}

func (h *handler) startOver(s *step, at int64) error {
	s.Change(chatlog.Add{ID: "reset/" + h.agent.ID, Data: chatlog.Notice{Event: chatlog.NoticeReset, Text: "the agent could not resume its session, so it starts over without what came before", At: at}})
	return s.call(acpconn.MethodSessionNew, h.newSession(), "")
}

func (h *handler) cwd() string {
	if session := h.harness.host.Sessions().Get(h.c.ID()); session != nil {
		return session.Directory
	}
	return ""
}

func (h *handler) setupFailed(s *step, got received, err error, stored []chatlog.Input) {
	if len(stored) > 0 {
		in := stored[0]
		s.Input(chatlog.Move{ID: in.ID, To: chatlog.InputSent})
		h.openRun(s, in, got.At)
		end := failedEnd(err)
		end.StopReason = chat.StopUnsent
		h.endRun(s, got, end)
	}
	h.harness.host.Logf("%s: chat %s: the agent refused its session: %v", h.harness.def.ID(), h.c.ID(), err)
	s.Stop()
}

func (h *handler) exitEnd(s *step, exit chat.Exit) chatlog.End {
	if prompt := s.waiting(acpconn.MethodSessionPrompt); prompt != nil && prompt.RPC > exit.Read {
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
	case result.StopReason == acpconn.StopCancelled && h.run.stopped:
		end.Outcome = chatlog.Interrupted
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
	if !approval.On(h.harness.host) {
		port{h, s}.Answer(request, approval.AllowOnce{})
		return s.failed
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
		if h.run != nil && h.run.compact == "" {
			h.chunk(s, n.Update.Kind, u, got)
		}
	case *acpconn.ToolCall:
		return h.toolCall(s, n.Update.Kind, u, got.At)
	case *acpconn.ConfigOptionUpdate:
		s.setConfig(u.ConfigOptions)
		if s.waiting(acpconn.MethodSetConfigOption) == nil && (h.model == nil || !h.model.Asked) {
			h.settled(s, got)
		}
	case *acpconn.CompactionUpdate:
		h.compactionUpdate(s, u, got)
	case *acpconn.UsageUpdate:
		if h.run != nil && h.run.compact != "" && !h.run.reportedCompaction {
			return nil
		}
		h.compactedTo(s, u.Used)
		h.usage = u
		h.lastUsed = u.Used
		if h.run != nil && h.run.own && u.Cost != nil {
			end := chatlog.End{Outcome: chatlog.Answered}
			if h.run.stopped {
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
		if kind != acpconn.UpdateToolCall || h.run == nil {
			return nil
		}
		call = chatlog.Call{Tool: chatlog.ToolOther, Status: chatlog.CallRunning, Started: at}
	}
	running := call.Status == chatlog.CallRunning
	mergeCall(&call, u, at)
	h.calls[u.ToolCallID] = call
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
	return chat.CatchUp(ctx, h.c.Log(), owed, len(h.tools()) > 0)
}

func (h *handler) pump(s *step, stored []chatlog.Input) error {
	if s.waiting(acpconn.MethodSessionPrompt) != nil || h.run != nil && h.run.own {
		if h.run == nil || h.run.cancelled {
			return nil
		}
		if !h.run.stopped {
			interrupt := chat.FirstInterrupt(stored)
			if interrupt == nil {
				return nil
			}
			notice := chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: &interrupt.Author, At: h.c.Now()}
			s.Change(chatlog.Add{ID: "stop/" + interrupt.ID, Data: notice})
			h.run.stopped = true
		}
		h.run.cancelled = true
		approval.Cancel(s.Step, port{h, s})
		if s.failed != nil {
			return s.failed
		}
		return s.Notify(acpconn.MethodSessionCancel, acpconn.CancelParams{SessionID: s.session})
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
	if switching, err := h.switchModel(s); switching || err != nil {
		return err
	}
	if len(stored) == 0 {
		return nil
	}
	in := stored[0]
	if interrupt := chat.FirstInterrupt(stored); interrupt != nil {
		in = *interrupt
	}
	var prompt []acpconn.ContentBlock
	if in.Compact != "" {
		prompt = []acpconn.ContentBlock{acpconn.TextBlock(chat.CompactCommand)}
	} else {
		prompt = h.promptInstructions(s, in.ID)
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
		h.run = &openRun{compact: in.Compact, compactInput: in.ID}
		h.afterStop = false
		h.turned = true
		return
	}
	user := chatlog.User{Input: in.ID, Author: in.Author, Text: in.Text, At: at}
	id := "u/" + in.ID
	s.Change(chatlog.Add{ID: id, Data: user})
	h.newest = chatlog.Entry{ID: id, Data: user}
	var trigger chatlog.CompactTrigger
	if chat.IsCompactCommand(in.Text) {
		trigger = chatlog.CompactRequest
	}
	h.awaitingSize, h.unprompted = false, false
	h.run = &openRun{compact: trigger}
	h.afterStop = false
	h.turned = true
}

func itoa(n int64) string { return strconv.FormatInt(n, 10) }

func (h *handler) endRun(s *step, got received, end chatlog.End) {
	if h.run != nil && h.run.compact != "" {
		h.finishCompactRun(s, &end)
	} else {
		h.compaction = s.EndCompaction(h.compaction, chatlog.NoticeCompactionFailed, "")
	}
	end.At = got.At
	end.Harness = string(h.harness.def.ID())
	id := "end/" + h.agent.ID + "/" + itoa(got.End)
	if got.Exited != nil {
		id = "end/" + h.agent.ID + "/exit"
	}
	s.Change(chatlog.Add{ID: id, Data: end})
	h.newest = chatlog.Entry{ID: id, Data: end}
	h.run = nil
	h.afterStop = end.Outcome == chatlog.Interrupted
	h.turned = true
	for toolCall, call := range h.calls {
		if call.Status != chatlog.CallRunning {
			delete(h.calls, toolCall)
		}
	}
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
	h.unprompted = true
	model, err := chat.ModelOf(ctx, h.c.Log())
	if err != nil {
		return err
	}
	h.model = model
	if h.given, err = chat.InstructionsOf(ctx, h.c.Log()); err != nil {
		return err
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
			h.calls[toolCall] = call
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
	switch d := e.Data.(type) {
	case chatlog.User:
		h.awaitingSize = false
		var trigger chatlog.CompactTrigger
		if chat.IsCompactCommand(d.Text) {
			trigger = chatlog.CompactRequest
		}
		h.run = &openRun{compact: trigger}
		h.afterStop = false
		h.unprompted = false
	case chatlog.End:
		h.run = nil
		h.afterStop = d.Outcome == chatlog.Interrupted
		h.unprompted = d.StopReason == chat.StopUnsent
		if d.Context != nil {
			h.lastUsed = d.Context.Used
		}
	case chatlog.Notice:
		if h.run != nil && d.Event == chatlog.NoticeInterrupted {
			h.run.stopped = true
		}
		h.unprompted = h.unprompted || d.Event == chatlog.NoticeReset
		if d.Model != nil {
			h.model = h.model.Then(*d.Model)
		}
		h.given = chat.InstructionsAfter(h.given, d)
	case chatlog.Assistant, chatlog.Reasoning, chatlog.Call:
		if h.run == nil {
			h.run = &openRun{own: true}
		}
	}
}

func mergeCall(c *chatlog.Call, u *acpconn.ToolCall, at int64) {
	if u.Kind != nil {
		c.Tool = toolKind(*u.Kind)
		c.Name = *u.Kind
	}
	if u.Title != nil {
		c.Title = *u.Title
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
	text, diff := contentOf(u.Content)
	if text != "" {
		c.Output = chat.Bound(text, c.Tool == chatlog.ToolExecute)
	}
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

func (h *handler) started(s *step, got received, options []acpconn.ConfigOption) {
	s.setConfig(options)
	if h.model == nil {
		h.settled(s, got)
	}
}

func (h *handler) switchModel(s *step) (bool, error) {
	if s.waiting(acpconn.MethodSetConfigOption) != nil {
		return true, nil
	}
	want := h.model
	if want == nil || want.Harness != h.harness.def.ID() || s.config.option(acpconn.CategoryModel) == nil {
		return false, nil
	}
	now := h.harness.model(s.config)
	set := func(category, value string) (bool, error) {
		params := acpconn.SetConfigOptionParams{SessionID: s.session, ConfigID: s.config.option(category).ID, Value: value}
		return true, s.call(acpconn.MethodSetConfigOption, params, "")
	}
	switch {
	case want.ID != "" && want.ID != now.ID && s.config.offers(acpconn.CategoryModel, want.ID):
		return set(acpconn.CategoryModel, want.ID)
	case want.ID != "" && want.ID != now.ID:
		h.noteModel(s, receivedAt(h.c.Now()), now, fmt.Sprintf("%s offers no model %s", h.harness.def.Harness.DisplayName, want.ID))
	case want.Effort != "" && want.Effort != now.Effort && s.config.offers(acpconn.CategoryThoughtLevel, want.Effort):
		return set(acpconn.CategoryThoughtLevel, want.Effort)
	case want.Effort != "" && want.Effort != now.Effort:
		h.noteModel(s, receivedAt(h.c.Now()), now, fmt.Sprintf("%s offers no effort %s on %s", h.harness.def.Harness.DisplayName, want.Effort, now.ID))
	case want.Asked:
		h.settled(s, receivedAt(h.c.Now()))
	}
	return false, nil
}

func (h *handler) settled(s *step, got received) {
	if now := h.harness.model(s.config); now.ID != "" && (h.model == nil || *h.model != now) {
		h.noteModel(s, got, now, "")
	}
}

func (h *handler) noteModel(s *step, got received, model chatlog.Model, text string) {
	s.notes++
	id := fmt.Sprintf("model/%s/%d/%d", h.agent.ID, s.Head.Position, s.notes)
	s.Change(chatlog.NoteModel{ID: id, Notice: chatlog.Notice{Event: chatlog.NoticeModel, Text: text, Model: &model, At: got.At}, Seen: h.seen})
	h.model = &model
}
