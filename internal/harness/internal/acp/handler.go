package acp

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"

	acpconn "github.com/victorarias/attn/internal/acp"
	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
)

const (
	stopUnsent = "unsent"
	outputMax  = 4096
	patchLines = 200
	pageSize   = 64
)

var setupMethods = []string{acpconn.MethodInitialize, acpconn.MethodSessionNew, acpconn.MethodSessionResume, acpconn.MethodSessionLoad}

type handler struct {
	c     *chat
	agent acpconn.Agent

	loaded     bool
	seen       int64
	newest     chatlog.Entry
	message    string
	run        *openRun
	usage      *acpconn.UsageUpdate
	model      *chatlog.Model
	caps       acpconn.AgentCapabilities
	turned     bool
	background bool

	calls      map[string]chatlog.Call
	afterStop  bool
	last       int64
	unprompted bool
	startup    string
}

type openRun struct {
	stopped   bool
	cancelled bool
	own       bool
}

type step struct {
	*acpconn.Step
	waits   map[int64]chatlog.Wait
	session string
	config  config
	exited  bool
	notes   int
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

func (h *handler) Step(st *acpconn.Step) error {
	ctx := h.c.h.host.Life().Context()
	if err := h.sync(ctx, st.Head.Position); err != nil {
		return err
	}
	s := &step{Step: st, waits: map[int64]chatlog.Wait{}, session: st.Head.AgentSession, config: configOf(st.Head.AgentConfig)}
	for _, w := range st.Waiting {
		s.waits[w.RPC] = w
	}
	stored, err := h.c.log.Stored(ctx)
	if err != nil {
		return err
	}
	h.c.report(st.Head.Position, s.waiting(acpconn.MethodSessionPrompt) != nil || len(stored) > 0 || h.run != nil && h.run.own, h.turned)
	h.turned = false
	if st.Head.Journal.Offset == 0 && s.waiting(acpconn.MethodInitialize) == nil {
		if err := s.call(acpconn.MethodInitialize, acpconn.InitializeParams{ProtocolVersion: acpconn.ProtocolVersion, ClientInfo: &acpconn.Implementation{Name: "attn", Version: "1"}}, ""); err != nil {
			return err
		}
	}
	for _, got := range st.Got {
		if err := h.take(s, got, stored); err != nil {
			return err
		}
	}
	if s.exited {
		return nil
	}
	if err := h.pump(s, stored); err != nil {
		return err
	}
	h.c.rest(h.agent, h.c.h.def.MarksBackground && s.session != "" && h.run == nil && len(stored) == 0 && !h.background)
	return nil
}

func (h *handler) take(s *step, got acpconn.Received, stored []chatlog.Input) error {
	switch {
	case got.Exited != nil:
		s.exited = true
		if h.run != nil && (h.run.own || s.waiting(acpconn.MethodSessionPrompt) != nil) {
			h.endRun(s, got, h.exitEnd(s, *got.Exited))
		}
		if got.Exited.Stderr != "" {
			h.c.h.host.Logf("%s: chat %s: agent %s exited %d: %s", h.c.h.def.ID(), h.c.id, h.agent.ID, got.Exited.Code, got.Exited.Stderr)
		}
	case got.Answers != nil:
		delete(s.waits, got.Answers.RPC)
		return h.answered(s, got, *got.Answers, stored)
	case got.Message == nil:
	case got.Message.IsRequest():
		return h.request(s, *got.Message)
	case got.Message.Method == acpconn.MethodSessionUpdate:
		if s.waiting(acpconn.MethodSessionLoad) == nil {
			return h.update(s, got)
		}
	}
	return nil
}

func (h *handler) answered(s *step, got acpconn.Received, w chatlog.Wait, stored []chatlog.Input) error {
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
		h.startup = metaText(m.Result, h.c.h.def.StartupMeta)
		h.started(s, got, session.ConfigOptions)
	case acpconn.MethodSessionResume, acpconn.MethodSessionLoad:
		if m.Error == nil {
			if loaded, err := acpconn.DecodeResult[acpconn.LoadSessionResult](m); err == nil {
				h.started(s, got, loaded.ConfigOptions)
			}
			return nil
		}
		h.c.h.host.Logf("%s: chat %s: %s refused: %v", h.c.h.def.ID(), h.c.id, w.Method, m.Error)
		if w.Method == acpconn.MethodSessionResume && h.caps.LoadSession {
			return s.call(acpconn.MethodSessionLoad, h.loadSession(s.session), "")
		}
		return h.startOver(s, got.At)
	case acpconn.MethodSetConfigOption:
		set, err := acpconn.DecodeResult[acpconn.SetConfigOptionResult](m)
		if err != nil {
			h.noteModel(s, got, h.c.h.model(s.config), "could not switch the model: "+err.Error())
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
		return h.startOver(s, h.c.now())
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

// instructions append attn's launch instructions as systemPrompt when the agent states it, else under the _meta path
// its definition names. Each session call carries them, because an agent that resumes in a new process builds its
// system prompt from that call alone.
func (h *handler) instructions(tools []acpconn.MCPServer) (*acpconn.SystemPrompt, map[string]any) {
	if !h.takesInstructionsInSession() {
		return nil, nil
	}
	path := h.c.h.def.InstructionsMeta
	text := h.c.h.host.Sessions().Instructions(h.c.id, len(tools) > 0)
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
	return h.caps.SessionCapabilities.SystemPrompt != nil || len(h.c.h.def.InstructionsMeta) > 0
}

// promptInstructions put attn's launch instructions in front of the first prompt an agent session takes, for an agent
// that takes them in no session call (F26). An agent without attn's tools gets them worded for the attn command.
func (h *handler) promptInstructions() []acpconn.ContentBlock {
	if !h.unprompted || h.takesInstructionsInSession() {
		return nil
	}
	text := h.c.h.host.Sessions().Instructions(h.c.id, len(h.tools()) > 0)
	if text == "" {
		return nil
	}
	return []acpconn.ContentBlock{acpconn.TextBlock(text)}
}

// tools are attn's MCP server for this chat alone, named again on each session call because the agent keeps none
// across them (F25).
func (h *handler) tools() []acpconn.MCPServer {
	tools, offered := h.c.h.host.ChatTools(h.c.id)
	if !offered {
		return []acpconn.MCPServer{}
	}
	if !h.c.h.def.HTTPTools {
		return []acpconn.MCPServer{}
	}
	auth := acpconn.HTTPHeader{Name: "Authorization", Value: "Bearer " + tools.Credential}
	return []acpconn.MCPServer{{Type: "http", Name: tools.Name, URL: tools.URL, Headers: []acpconn.HTTPHeader{auth}}}
}

// startOver opens a new session for a chat whose agent cannot take its old one back, and says so in the chat.
func (h *handler) startOver(s *step, at int64) error {
	s.Change(chatlog.Add{ID: "reset/" + h.agent.ID, Data: chatlog.Notice{Event: chatlog.NoticeReset, Text: "the agent could not resume its session, so it starts over without what came before", At: at}})
	return s.call(acpconn.MethodSessionNew, h.newSession(), "")
}

func (h *handler) cwd() string {
	if session := h.c.h.host.Sessions().Get(h.c.id); session != nil {
		return session.Directory
	}
	return ""
}

func (h *handler) setupFailed(s *step, got acpconn.Received, err error, stored []chatlog.Input) {
	if len(stored) > 0 {
		in := stored[0]
		s.Input(chatlog.Move{ID: in.ID, To: chatlog.InputSent})
		h.openRun(s, in, got.At)
		end := failedEnd(err)
		end.StopReason = stopUnsent
		h.endRun(s, got, end)
	}
	h.c.h.host.Logf("%s: chat %s: the agent refused its session: %v", h.c.h.def.ID(), h.c.id, err)
	h.c.stopAgent(h.agent)
}

// exitEnd ends the run an agent's exit left open: cut short once the agent read its prompt, and unsent before, so
// continue sends the words again.
func (h *handler) exitEnd(s *step, exit acpconn.Exit) chatlog.End {
	if prompt := s.waiting(acpconn.MethodSessionPrompt); prompt != nil && prompt.RPC > exit.Read {
		return chatlog.End{Outcome: chatlog.Failed, StopReason: stopUnsent, Message: "the agent ended before it read these words"}
	}
	return chatlog.End{Outcome: chatlog.CutShort, Calls: h.unreturned()}
}

// failedEnd ends a run the agent failed with err, as signed out when the agent asks for a sign-in, so the chat offers
// one.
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

func (h *handler) request(s *step, m acpconn.Message) error {
	if m.Method != acpconn.MethodRequestPermission {
		return s.ReplyError(*m.ID, -32601, "attn offers no "+m.Method)
	}
	asked, err := acpconn.DecodeParams[acpconn.RequestPermissionParams](m)
	if err != nil {
		return s.ReplyError(*m.ID, -32602, err.Error())
	}
	return s.Reply(*m.ID, acpconn.RequestPermissionResult{Outcome: allow(asked.Options)})
}

func allow(options []acpconn.PermissionOption) acpconn.PermissionOutcome {
	for _, kind := range []string{acpconn.AllowOnce, acpconn.AllowAlways} {
		for _, o := range options {
			if o.Kind == kind {
				return acpconn.PermissionOutcome{Outcome: "selected", OptionID: o.OptionID}
			}
		}
	}
	return acpconn.PermissionOutcome{Outcome: "cancelled"}
}

func (h *handler) update(s *step, got acpconn.Received) error {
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
		if h.takesWork(s) {
			h.chunk(s, n.Update.Kind, u, got)
		}
	case *acpconn.ToolCall:
		return h.toolCall(s, n.Update.Kind, u, got.At)
	case *acpconn.ConfigOptionUpdate:
		s.setConfig(u.ConfigOptions)
		if s.waiting(acpconn.MethodSetConfigOption) == nil && (h.model == nil || !h.model.Asked) {
			h.settled(s, got)
		}
	case *acpconn.UsageUpdate:
		h.usage = u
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

// startupNotice says whether the chunk is the notice the agent's answer to session/new carried under its definition's
// StartupMeta, which it sends with no prompt open but attn may read after its first prompt.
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

// takesWork opens a run for work the agent started by itself, such as after a background command ended (F20), and
// says whether a run is open to take new work. Between a stop and the next prompt the agent starts no work of its
// own, so what it sends then is the stopped work's and opens no run.
func (h *handler) takesWork(s *step) bool {
	if h.run == nil && h.c.h.def.OwnWork && !h.afterStop && s.session != "" && s.waiting(setupMethods...) == nil {
		h.run = &openRun{own: true}
		h.turned = true
	}
	return h.run != nil
}

func (h *handler) chunk(s *step, kind string, u *acpconn.ContentChunk, got acpconn.Received) {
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

// toolCall sets a call the chat has, whichever run it began in, and adds a call only when the agent starts it.
func (h *handler) toolCall(s *step, kind string, u *acpconn.ToolCall, at int64) error {
	id := callID(h.agent.ID, u.ToolCallID)
	call, known, err := h.call(u.ToolCallID)
	if err != nil {
		return err
	}
	if !known {
		if kind != acpconn.UpdateToolCall || !h.takesWork(s) {
			return nil
		}
		call = chatlog.Call{Tool: chatlog.ToolOther, Status: chatlog.CallRunning, Started: at}
	}
	running := call.Status == chatlog.CallRunning
	mergeCall(&call, u, at)
	h.calls[u.ToolCallID] = call
	if running && call.Status == chatlog.CallDone {
		h.reportTool(call)
	}
	h.background = h.background || call.Task != ""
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
	e, found, err := h.c.log.Entry(h.c.h.host.Life().Context(), callID(h.agent.ID, toolCall))
	if err != nil || !found {
		return chatlog.Call{}, false, err
	}
	call, ok := e.Data.(chatlog.Call)
	return call, ok, nil
}

func callID(agent, toolCall string) string { return "c/" + agent + "/" + toolCall }

// pump sends the agent the oldest stored input when no run is open, and cancels an open run that a stop or an
// interrupting input ended, whether a prompt started it or the agent did.
func (h *handler) pump(s *step, stored []chatlog.Input) error {
	if s.waiting(acpconn.MethodSessionPrompt) != nil || h.run != nil && h.run.own {
		if h.run == nil || h.run.cancelled {
			return nil
		}
		if !h.run.stopped {
			interrupt := firstInterrupt(stored)
			if interrupt == nil {
				return nil
			}
			notice := chatlog.Notice{Event: chatlog.NoticeInterrupted, Author: &interrupt.Author, At: h.c.now()}
			s.Change(chatlog.Add{ID: "stop/" + interrupt.ID, Data: notice})
			h.run.stopped = true
		}
		h.run.cancelled = true
		return s.Notify(acpconn.MethodSessionCancel, acpconn.CancelParams{SessionID: s.session})
	}
	if h.c.leavesFor(s.Head) != nil {
		if !h.c.leaving(h.agent) {
			h.c.stopAgent(h.agent)
		}
		return nil
	}
	if s.session == "" || s.waiting(setupMethods...) != nil || h.c.leaving(h.agent) {
		return nil
	}
	if switching, err := h.switchModel(s); switching || err != nil {
		return err
	}
	if len(stored) == 0 {
		return nil
	}
	in := stored[0]
	if interrupt := firstInterrupt(stored); interrupt != nil {
		in = *interrupt
	}
	prompt := h.promptInstructions()
	if owed := s.Head.Owed; owed != nil {
		told, err := h.catchUp(h.c.h.host.Life().Context(), *owed)
		if err != nil {
			return err
		}
		if told != "" {
			prompt = append(prompt, acpconn.TextBlock(told))
		}
		s.SetCaughtUp()
	}
	prompt = append(prompt, acpconn.TextBlock(in.Text))
	if err := s.call(acpconn.MethodSessionPrompt, acpconn.PromptParams{SessionID: s.session, Prompt: prompt}, in.ID); err != nil {
		return err
	}
	pausepoint.At(pausepoint.ACPPromptOwed)
	s.Input(chatlog.Move{ID: in.ID, To: chatlog.InputSent})
	h.openRun(s, in, h.c.now())
	h.c.h.host.Events().Prompt(harness.FromSession(h.c.id), h.c.h.host.Clock().Now(), harness.Prompt{Text: in.Text, Live: true, Titles: true})
	return nil
}

func firstInterrupt(stored []chatlog.Input) *chatlog.Input {
	for i := range stored {
		if stored[i].Turn == harness.Interrupt {
			return &stored[i]
		}
	}
	return nil
}

func (h *handler) openRun(s *step, in chatlog.Input, at int64) {
	user := chatlog.User{Input: in.ID, Author: in.Author, Text: in.Text, At: at}
	id := "u/" + in.ID
	s.Change(chatlog.Add{ID: id, Data: user})
	h.newest = chatlog.Entry{ID: id, Data: user}
	h.run = &openRun{}
	h.afterStop = false
	h.turned = true
}

func itoa(n int64) string { return strconv.FormatInt(n, 10) }

func (h *handler) endRun(s *step, got acpconn.Received, end chatlog.End) {
	end.At = got.At
	end.Harness = string(h.c.h.def.ID())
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
		h.reportUsage(ctx)
		return nil
	}
	if position <= h.seen {
		return nil
	}
	read, err := h.c.log.Changed(ctx, h.seen)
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
		h.c.h.host.Events().Replied(h.c.id)
	}
	if ended {
		h.reportUsage(ctx)
	}
	return nil
}

func (h *handler) load(ctx context.Context) error {
	background, err := h.c.log.Backgrounded(ctx, callID(h.agent.ID, ""))
	if err != nil {
		return err
	}
	h.background = background
	h.unprompted = true
	model, err := chatModel(ctx, h.c.log)
	if err != nil {
		return err
	}
	h.model = model
	var run []chatlog.Entry
	before := int64(0)
	for {
		page, err := h.c.log.Page(ctx, before, pageSize)
		if err != nil {
			return err
		}
		h.seen = max(h.seen, page.Position)
		for i := len(page.Entries) - 1; i >= 0; i-- {
			e := page.Entries[i]
			run = append(run, e)
			switch e.Data.(type) {
			case chatlog.User, chatlog.End:
				for j := len(run) - 1; j >= 0; j-- {
					h.observe(run[j])
				}
				return nil
			}
		}
		if len(page.Entries) < pageSize {
			for j := len(run) - 1; j >= 0; j-- {
				h.observe(run[j])
			}
			return nil
		}
		before = page.Entries[0].Seq
	}
}

// observe learns an entry of the log. An entry it saw before and finds changed is a call set again, which opens
// no run.
func (h *handler) observe(e chatlog.Entry) {
	if call, ok := e.Data.(chatlog.Call); ok {
		if toolCall, ours := strings.CutPrefix(e.ID, callID(h.agent.ID, "")); ours {
			h.calls[toolCall] = call
			h.background = h.background || call.Task != ""
		}
	}
	if e.Seq <= h.last {
		return
	}
	h.last = e.Seq
	h.newest = e
	switch d := e.Data.(type) {
	case chatlog.User:
		h.run = &openRun{}
		h.afterStop = false
		h.unprompted = false
	case chatlog.End:
		h.run = nil
		h.afterStop = d.Outcome == chatlog.Interrupted
		h.unprompted = d.StopReason == stopUnsent
	case chatlog.Notice:
		if h.run != nil && d.Event == chatlog.NoticeInterrupted {
			h.run.stopped = true
		}
		h.unprompted = h.unprompted || d.Event == chatlog.NoticeReset
		if d.Model != nil {
			h.model = d.Model
		}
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
		if subject := subjectOf(u.RawInput); subject != "" {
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
		c.Output = bound(text, c.Tool == chatlog.ToolExecute)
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

var subjectKeys = []string{"command", "file_path", "path", "pattern", "url", "query"}

func subjectOf(raw json.RawMessage) string {
	var args map[string]any
	if json.Unmarshal(raw, &args) != nil {
		return ""
	}
	for _, key := range subjectKeys {
		if s, ok := args[key].(string); ok && s != "" {
			return s
		}
	}
	return ""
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
	var removed []string
	if c.OldText != nil && *c.OldText != "" {
		removed = strings.Split(strings.TrimSuffix(*c.OldText, "\n"), "\n")
	}
	var added []string
	if c.NewText != "" {
		added = strings.Split(strings.TrimSuffix(c.NewText, "\n"), "\n")
	}
	d := &chatlog.Diff{Added: len(added), Removed: len(removed)}
	var patch []string
	for _, l := range removed {
		patch = append(patch, "-"+l)
	}
	for _, l := range added {
		patch = append(patch, "+"+l)
	}
	if len(patch) > patchLines {
		patch, d.Truncated = patch[:patchLines], true
	}
	d.Patch = strings.Join(patch, "\n")
	return d
}

func bound(text string, tail bool) chatlog.Output {
	r := []rune(text)
	if len(r) <= outputMax {
		return chatlog.Output{Text: text}
	}
	if tail {
		return chatlog.Output{Text: string(r[len(r)-outputMax:]), Truncated: true}
	}
	return chatlog.Output{Text: string(r[:outputMax]), Truncated: true}
}

// started takes what a new or resumed session runs on. A chat that has not run before takes the agent's model; a
// chat that has keeps its own, which the next step asks of the agent.
func (h *handler) started(s *step, got acpconn.Received, options []acpconn.ConfigOption) {
	s.setConfig(options)
	if h.model == nil {
		h.settled(s, got)
	}
}

// switchModel asks the agent for the chat's model, then its effort, one call at a time, before the next prompt. Once
// the agent runs on them, or offers no way to, the chat records what it runs on. It says whether a call waits.
func (h *handler) switchModel(s *step) (bool, error) {
	if s.waiting(acpconn.MethodSetConfigOption) != nil {
		return true, nil
	}
	want := h.model
	if want == nil || want.Harness != h.c.h.def.ID() || s.config.option(acpconn.CategoryModel) == nil {
		return false, nil
	}
	now := h.c.h.model(s.config)
	set := func(category, value string) (bool, error) {
		params := acpconn.SetConfigOptionParams{SessionID: s.session, ConfigID: s.config.option(category).ID, Value: value}
		return true, s.call(acpconn.MethodSetConfigOption, params, "")
	}
	switch {
	case want.ID != "" && want.ID != now.ID && s.config.offers(acpconn.CategoryModel, want.ID):
		return set(acpconn.CategoryModel, want.ID)
	case want.ID != "" && want.ID != now.ID:
		h.noteModel(s, acpconn.Received{At: h.c.now()}, now, fmt.Sprintf("%s offers no model %s", h.c.h.def.Harness.DisplayName, want.ID))
	case want.Effort != "" && want.Effort != now.Effort && s.config.offers(acpconn.CategoryThoughtLevel, want.Effort):
		return set(acpconn.CategoryThoughtLevel, want.Effort)
	case want.Effort != "" && want.Effort != now.Effort:
		h.noteModel(s, acpconn.Received{At: h.c.now()}, now, fmt.Sprintf("%s offers no effort %s on %s", h.c.h.def.Harness.DisplayName, want.Effort, now.ID))
	case want.Asked:
		h.settled(s, acpconn.Received{At: h.c.now()})
	}
	return false, nil
}

// settled records what the agent runs on as the chat's model, when the chat holds another.
func (h *handler) settled(s *step, got acpconn.Received) {
	if now := h.c.h.model(s.config); now.ID != "" && (h.model == nil || *h.model != now) {
		h.noteModel(s, got, now, "")
	}
}

// noteModel makes model the chat's model; text, when the agent did not take the model the person picked, says why.
func (h *handler) noteModel(s *step, got acpconn.Received, model chatlog.Model, text string) {
	s.notes++
	id := fmt.Sprintf("model/%s/%d/%d", h.agent.ID, s.Head.Position, s.notes)
	s.Change(chatlog.Add{ID: id, Data: chatlog.Notice{Event: chatlog.NoticeModel, Text: text, Model: &model, At: got.At}})
	h.model = &model
}
